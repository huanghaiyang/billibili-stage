//! Bilibili 公开接口客户端：热门、排行榜、WBI 搜索、视频详情、播放地址、评论与账号信息。
//!
//! 所有网络访问都带浏览器 UA 与 Referer；匿名会话会先取 `buvid3/buvid4` 与 WBI 密钥，
//! 保证未登录时也能搜索与拿到 720P 的 MP4 直链。

use std::collections::BTreeMap;
use std::time::Duration;

use md5::{Digest, Md5};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;
use tokio::sync::RwLock;

use crate::protocol::{
    AccountInfo, CommentItem, CommentsResponse, PlayInfo, RelatedResponse, SearchResponse,
    VideoCard, VideoDetail, VideoPage,
};
use crate::util::{clean_desc, format_count, normalize_pic, now_ts, strip_html};

pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const API_BASE: &str = "https://api.bilibili.com";
const WBI_MIXIN_TABLE: [usize; 64] = [
    46, 47, 18, 2, 53, 8, 23, 32, 15, 50, 10, 31, 58, 3, 45, 35, 27, 43, 5, 49, 33, 9, 42, 19, 29,
    28, 14, 39, 12, 38, 41, 13, 37, 48, 7, 16, 24, 55, 40, 61, 26, 17, 0, 1, 60, 51, 30, 4, 22, 25,
    54, 21, 56, 59, 6, 63, 57, 62, 11, 36, 20, 34, 44, 52,
];

#[derive(Debug, thiserror::Error)]
pub enum BiliError {
    #[error("网络请求失败：{0}")]
    Network(String),
    #[error("B 站接口返回错误（{code}）：{message}")]
    Api { code: i64, message: String },
    #[error("数据解析失败：{0}")]
    Parse(String),
}

impl From<reqwest::Error> for BiliError {
    fn from(e: reqwest::Error) -> Self {
        BiliError::Network(e.to_string())
    }
}

#[derive(Debug, Clone, Default)]
struct Session {
    buvid3: String,
    buvid4: String,
    mixin_key: String,
    keys_at: i64,
}

#[derive(Debug, Clone, Default)]
struct SessionSnapshot {
    mixin_key: String,
}

pub struct BiliClient {
    http: reqwest::Client,
    session: RwLock<Session>,
    sessdata: RwLock<String>,
}

impl BiliClient {
    pub fn new() -> Result<Self, BiliError> {
        let http = reqwest::Client::builder()
            .user_agent(UA)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(25))
            .redirect(reqwest::redirect::Policy::limited(6))
            .build()?;
        Ok(Self {
            http,
            session: RwLock::new(Session::default()),
            sessdata: RwLock::new(String::new()),
        })
    }

    pub async fn set_sessdata(&self, value: &str) {
        *self.sessdata.write().await = value.trim().to_string();
    }

    pub async fn sessdata(&self) -> String {
        self.sessdata.read().await.clone()
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    async fn cookie_header(&self) -> String {
        let s = self.session.read().await.clone();
        let mut parts = Vec::new();
        if !s.buvid3.is_empty() {
            parts.push(format!("buvid3={}", s.buvid3));
        }
        if !s.buvid4.is_empty() {
            parts.push(format!("buvid4={}", s.buvid4));
        }
        let sess = self.sessdata.read().await.clone();
        if !sess.is_empty() {
            parts.push(format!("SESSDATA={sess}"));
        }
        parts.join("; ")
    }

    async fn ensure_session(&self) -> Result<SessionSnapshot, BiliError> {
        let cur = self.session.read().await.clone();
        let fresh = !cur.mixin_key.is_empty() && now_ts() - cur.keys_at < 6 * 3600;
        if fresh {
            return Ok(SessionSnapshot {
                mixin_key: cur.mixin_key,
            });
        }
        // 1) 匿名指纹
        let spi = self
            .get_json_with_cookie(
                &format!("{API_BASE}/x/frontend/finger/spi"),
                "",
                "https://www.bilibili.com/",
            )
            .await
            .unwrap_or(Value::Null);
        let buvid3 = spi["data"]["b_3"].as_str().unwrap_or("").to_string();
        let buvid4 = spi["data"]["b_4"].as_str().unwrap_or("").to_string();

        // 2) WBI 密钥（nav 接口未登录也会返回 wbi_img）
        let nav = self
            .get_json_with_cookie(
                &format!("{API_BASE}/x/web-interface/nav"),
                &{
                    let mut c = Vec::new();
                    if !buvid3.is_empty() {
                        c.push(format!("buvid3={buvid3}"));
                    }
                    if !buvid4.is_empty() {
                        c.push(format!("buvid4={buvid4}"));
                    }
                    c.join("; ")
                },
                "https://www.bilibili.com/",
            )
            .await?;
        let img_url = nav["data"]["wbi_img"]["img_url"].as_str().unwrap_or("");
        let sub_url = nav["data"]["wbi_img"]["sub_url"].as_str().unwrap_or("");
        let img_key = img_url.rsplit('/').next().unwrap_or("").split('.').next().unwrap_or("");
        let sub_key = sub_url.rsplit('/').next().unwrap_or("").split('.').next().unwrap_or("");
        let mixin_key = mixin_key_for(img_key, sub_key);

        let mut s = self.session.write().await;
        s.buvid3 = buvid3.clone();
        s.buvid4 = buvid4.clone();
        if !mixin_key.is_empty() {
            s.mixin_key = mixin_key.clone();
        }
        s.keys_at = now_ts();
        Ok(SessionSnapshot {
            mixin_key: s.mixin_key.clone(),
        })
    }

    async fn get_json_with_cookie(
        &self,
        url: &str,
        cookie: &str,
        referer: &str,
    ) -> Result<Value, BiliError> {
        let mut req = self
            .http
            .get(url)
            .header(reqwest::header::REFERER, referer)
            .header(reqwest::header::ACCEPT, "application/json, text/plain, */*");
        if !cookie.is_empty() {
            req = req.header(reqwest::header::COOKIE, cookie);
        }
        let resp = req.send().await?;
        let status = resp.status();
        if status == reqwest::StatusCode::PRECONDITION_FAILED {
            return Err(BiliError::Api {
                code: 412,
                message: "请求被风控拦截（412），请稍后重试或在设置中填入 SESSDATA".into(),
            });
        }
        let text = resp.text().await?;
        let v: Value = serde_json::from_str(&text)
            .map_err(|e| BiliError::Parse(format!("返回不是合法 JSON（HTTP {status}）：{e}")))?;
        Ok(v)
    }

    async fn get_api(&self, url: &str) -> Result<Value, BiliError> {
        let _ = self.ensure_session().await;
        let cookie = self.cookie_header().await;
        let v = self
            .get_json_with_cookie(url, &cookie, "https://www.bilibili.com/")
            .await?;
        let code = v["code"].as_i64().unwrap_or(-1);
        if code != 0 {
            let msg = v["message"].as_str().unwrap_or("未知错误").to_string();
            return Err(BiliError::Api { code, message: msg });
        }
        Ok(v["data"].clone())
    }

    /// 热门列表（`popular`）。
    pub async fn popular(&self, page: u32, ps: u32) -> Result<Vec<VideoCard>, BiliError> {
        let data = self
            .get_api(&format!("{API_BASE}/x/web-interface/popular?ps={ps}&pn={page}"))
            .await?;
        Ok(parse_card_list(data["list"].as_array(), CardSource::Standard))
    }

    /// 排行榜（`ranking/v2`，仅支持主分区）。支持全部主分区中除番剧/国创/资讯等 PGC 分区外的 20 个 rid。
    pub async fn ranking(&self, rid: u32, limit: usize) -> Result<Vec<VideoCard>, BiliError> {
        let data = self
            .get_api(&format!(
                "{API_BASE}/x/web-interface/ranking/v2?rid={rid}&type=all"
            ))
            .await?;
        let mut cards = parse_card_list(data["list"].as_array(), CardSource::Standard);
        cards.truncate(limit);
        Ok(cards)
    }

    /// 主分区近期投稿（`newlist`）。适用于没有排行榜的主分区（番剧 13 / 国创 167 / 资讯 202）以及旧分区兜底。
    pub async fn zone_newlist(&self, rid: u32, pn: u32, ps: u32) -> Result<Vec<VideoCard>, BiliError> {
        let data = self
            .get_api(&format!(
                "{API_BASE}/x/web-interface/newlist?rid={rid}&type=0&pn={pn}&ps={ps}"
            ))
            .await?;
        Ok(parse_card_list(data["archives"].as_array(), CardSource::Standard))
    }

    /// 分区近期热门（`newlist_rank`，主分区与二级分区 tid 均可）。
    pub async fn zone_rank(&self, tid: u32, days: i64, limit: usize) -> Result<Vec<VideoCard>, BiliError> {
        let now = now_ts();
        let to = ymd_compact_utc8(now);
        let from = ymd_compact_utc8(now - days.max(1) * 86_400);
        let data = self
            .get_api(&format!(
                "{API_BASE}/x/web-interface/newlist_rank?search_type=video&view_type=hot_rank&order=click&cate_id={tid}&page=1&pagesize={limit}&time_from={from}&time_to={to}"
            ))
            .await?;
        let mut cards = parse_card_list(data["result"].as_array(), CardSource::Search);
        cards.truncate(limit);
        Ok(cards)
    }

    /// 二级分区视频流：newlist_rank（近 7 天 → 近 30 天）→ 子分区 newlist → 父主分区投稿/排行按 tname 过滤 → 旧版分区排行。
    pub async fn zone_feed(
        &self,
        tid: u32,
        parent_rid: u32,
        label: &str,
        limit: usize,
    ) -> Result<Vec<VideoCard>, BiliError> {
        let mut last_err: Option<BiliError> = None;
        // 1) 分区近期热门（与 B 站分区页同源）：近 7 天；不足一半时放宽到近 30 天
        let mut ranked: Vec<VideoCard> = Vec::new();
        match self.zone_rank(tid, 7, limit).await {
            Ok(cards) => ranked = cards,
            Err(e) => last_err = Some(e),
        }
        if ranked.len() < limit / 2 {
            match self.zone_rank(tid, 30, limit).await {
                Ok(cards) if cards.len() > ranked.len() => ranked = cards,
                Ok(_) => {}
                Err(e) => last_err = Some(e),
            }
        }
        if ranked.len() >= limit / 2 {
            ranked.truncate(limit);
            stamp_zone(&mut ranked, tid, label);
            return Ok(ranked);
        }
        // 2) 兜底：子分区 newlist + 父主分区热门池（ranking/v2 + newlist）按二级分区名过滤；
        //    部分新建二级分区（仿妆cos / 短片 / 影视综合 / 国产剧 / 海外剧等）在 newlist_rank 暂无结果。
        let mut candidates: Vec<VideoCard> = self.zone_newlist(tid, 1, limit as u32).await.unwrap_or_default();
        if parent_rid != 0 {
            let mut pool = self.ranking(parent_rid, 100).await.unwrap_or_default();
            if let Ok(mut latest) = self.zone_newlist(parent_rid, 1, 50).await {
                pool.append(&mut latest);
            }
            let filtered = filter_by_tname(pool, label, limit);
            if filtered.len() > candidates.len() {
                candidates = filtered;
            }
        }
        if candidates.len() < ranked.len() {
            candidates = ranked;
        }
        if !candidates.is_empty() {
            candidates.truncate(limit);
            stamp_zone(&mut candidates, tid, label);
            return Ok(candidates);
        }
        // 3) 旧版分区排行接口最后兜底
        if let Ok(data) = self
            .get_api(&format!("{API_BASE}/x/web-interface/ranking/region?rid={tid}"))
            .await
        {
            let mut cards = parse_region_cards(&data, tid, label);
            if !cards.is_empty() {
                cards.truncate(limit);
                stamp_zone(&mut cards, tid, label);
                return Ok(cards);
            }
        }
        match last_err {
            Some(e) => Err(e),
            None => Ok(Vec::new()),
        }
    }

    /// WBI 签名搜索。
    pub async fn search(&self, keyword: &str, page: u32) -> Result<SearchResponse, BiliError> {
        let keyword = keyword.trim();
        if keyword.is_empty() {
            return Ok(SearchResponse::default());
        }
        let sess = self.ensure_session().await?;
        let mut params: Vec<(String, String)> = vec![
            ("search_type".into(), "video".into()),
            ("keyword".into(), keyword.to_string()),
            ("page".into(), page.max(1).to_string()),
            ("page_size".into(), "20".into()),
        ];
        let query = wbi_sign(&mut params, &sess.mixin_key, now_ts());
        let url = format!("{API_BASE}/x/web-interface/wbi/search/type?{query}");
        let cookie = self.cookie_header().await;
        let v = self
            .get_json_with_cookie(&url, &cookie, "https://search.bilibili.com/")
            .await?;
        let code = v["code"].as_i64().unwrap_or(-1);
        if code != 0 {
            return Err(BiliError::Api {
                code,
                message: v["message"].as_str().unwrap_or("搜索失败").to_string(),
            });
        }
        let data = &v["data"];
        let items = parse_card_list(data["result"].as_array(), CardSource::Search);
        let pages = data["numPages"].as_u64().unwrap_or(1).max(1) as u32;
        let total = data["numResults"].as_u64().unwrap_or(items.len() as u64);
        Ok(SearchResponse {
            keyword: keyword.to_string(),
            page,
            pages,
            total,
            items,
        })
    }

    /// 视频详情（含分 P 与标签）。
    pub async fn view(&self, bvid: &str) -> Result<VideoDetail, BiliError> {
        let data = self
            .get_api(&format!(
                "{API_BASE}/x/web-interface/view?bvid={}",
                urlencoding::encode(bvid)
            ))
            .await?;
        let video = parse_card(&data, CardSource::Standard);
        let cid = data["cid"].as_u64().unwrap_or(0);
        let desc = clean_desc(data["desc"].as_str().unwrap_or(""));
        let pages: Vec<VideoPage> = data["pages"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|p| VideoPage {
                        cid: p["cid"].as_u64().unwrap_or(0),
                        page: p["page"].as_i64().unwrap_or(1) as i32,
                        part: p["part"].as_str().unwrap_or("正片").to_string(),
                        duration: p["duration"].as_u64().unwrap_or(0) as u32,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut video = video;
        video.desc = desc.clone();
        if video.cid.is_none() && cid != 0 {
            video.cid = Some(cid);
        }
        let tags = self.tags(bvid).await.unwrap_or_default();
        Ok(VideoDetail {
            video,
            cid,
            pages,
            desc,
            tags,
            fetched_at: now_ts(),
        })
    }

    async fn tags(&self, bvid: &str) -> Result<Vec<String>, BiliError> {
        let data = self
            .get_api(&format!(
                "{API_BASE}/x/tag/archive/tags?bvid={}",
                urlencoding::encode(bvid)
            ))
            .await?;
        Ok(data
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| t["tag_name"].as_str().map(str::to_string))
                    .take(10)
                    .collect()
            })
            .unwrap_or_default())
    }

    /// 相关推荐。
    pub async fn related(&self, bvid: &str) -> Result<RelatedResponse, BiliError> {
        let data = self
            .get_api(&format!(
                "{API_BASE}/x/web-interface/archive/related?bvid={}",
                urlencoding::encode(bvid)
            ))
            .await?;
        let mut items = parse_card_list(data.as_array(), CardSource::Standard);
        items.retain(|c| !c.bvid.is_empty());
        items.truncate(14);
        Ok(RelatedResponse { items })
    }

    /// 播放地址：优先要 `platform=html5` 的单文件 MP4（WebView/浏览器可直接播放，未登录 720P）。
    pub async fn playurl(&self, bvid: &str, cid: u64) -> Result<PlayInfo, BiliError> {
        let _ = self.ensure_session().await;
        let cookie = self.cookie_header().await;
        let url = format!(
            "{API_BASE}/x/player/playurl?bvid={}&cid={cid}&qn=80&fnval=16&fnver=0&fourk=1&otype=json&platform=html5&high_quality=1",
            urlencoding::encode(bvid)
        );
        let v = self
            .get_json_with_cookie(&url, &cookie, "https://www.bilibili.com/")
            .await?;
        let code = v["code"].as_i64().unwrap_or(-1);
        if code != 0 {
            return Err(BiliError::Api {
                code,
                message: v["message"].as_str().unwrap_or("获取播放地址失败").to_string(),
            });
        }
        let data = &v["data"];
        let quality = data["quality"].as_u64().unwrap_or(64) as u32;
        let accept_quality: Vec<u32> = data["accept_quality"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_u64().map(|n| n as u32)).collect())
            .unwrap_or_default();
        let accept_description: Vec<String> = data["accept_description"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let mut urls = Vec::new();
        let mut segments = Vec::new();
        let mut size = 0u64;
        if let Some(durl) = data["durl"].as_array() {
            for seg in durl.iter().take(3) {
                if let Some(u) = seg["url"].as_str() {
                    urls.push(u.to_string());
                    segments.push(seg["length"].as_f64().unwrap_or(0.0) / 1000.0);
                    size += seg["size"].as_u64().unwrap_or(0);
                }
            }
        }
        if urls.is_empty() {
            // 兜底：部分稿件只下发 DASH，取最低码率的视频流（无音轨）。
            if let Some(dash) = data.get("dash") {
                let videos = dash["video"].as_array();
                if let Some(best) = videos.and_then(|v| {
                    v.iter()
                        .filter_map(|s| s["baseUrl"].as_str().or_else(|| s["base_url"].as_str()))
                        .next()
                }) {
                    urls.push(best.to_string());
                    segments.push(data["timelength"].as_f64().unwrap_or(0.0) / 1000.0);
                }
            }
        }
        let duration = (data["timelength"].as_f64().unwrap_or(0.0) / 1000.0).round() as u32;
        let logged_in = !self.sessdata.read().await.is_empty();
        let quality_label = accept_description
            .iter()
            .zip(accept_quality.iter())
            .find(|(_, q)| **q == quality)
            .map(|(d, _)| d.clone())
            .unwrap_or_else(|| match quality {
                16 => "流畅 360P".into(),
                32 => "清晰 480P".into(),
                64 => "高清 720P".into(),
                80 => "高清 1080P".into(),
                _ => format!("画质 {quality}"),
            });
        Ok(PlayInfo {
            bvid: bvid.to_string(),
            cid,
            quality,
            quality_label,
            format: data["format"].as_str().unwrap_or("mp4").to_string(),
            duration,
            urls,
            segments,
            size,
            accept_quality,
            accept_description,
            logged_in,
        })
    }

    /// 热门评论。
    pub async fn comments(&self, aid: u64) -> Result<CommentsResponse, BiliError> {
        let data = self
            .get_api(&format!(
                "{API_BASE}/x/v2/reply?type=1&oid={aid}&sort=1&pn=1&ps=20"
            ))
            .await?;
        let total = data["page"]["count"].as_u64().unwrap_or(0);
        let upper_mid = data["upper"]["mid"].as_u64().unwrap_or(0);
        let mut items = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for key in ["top_replies", "replies"] {
            if let Some(arr) = data[key].as_array() {
                for r in arr {
                    let id = r["rpid"].as_u64().unwrap_or(0);
                    if id == 0 || !seen.insert(id) {
                        continue;
                    }
                    items.push(CommentItem {
                        id,
                        author: r["member"]["uname"].as_str().unwrap_or("匿名用户").to_string(),
                        avatar: normalize_pic(r["member"]["avatar"].as_str().unwrap_or("")),
                        message: r["content"]["message"].as_str().unwrap_or("").trim().to_string(),
                        like: r["like"].as_u64().unwrap_or(0),
                        ctime: r["ctime"].as_i64().unwrap_or(0),
                        is_up: r["mid"].as_u64().unwrap_or(0) == upper_mid && upper_mid != 0,
                    });
                }
            }
        }
        items.truncate(20);
        Ok(CommentsResponse { total, items })
    }

    /// 查询当前账号状态（无 SESSDATA 时返回未登录）。
    pub async fn account(&self) -> Result<AccountInfo, BiliError> {
        let _ = self.ensure_session().await;
        let cookie = self.cookie_header().await;
        let v = self
            .get_json_with_cookie(&format!("{API_BASE}/x/web-interface/nav"), &cookie, "https://www.bilibili.com/")
            .await?;
        let d = &v["data"];
        let logged = d["isLogin"].as_bool().unwrap_or(false);
        Ok(AccountInfo {
            logged_in: logged,
            uname: if logged {
                d["uname"].as_str().unwrap_or("").to_string()
            } else {
                String::new()
            },
            mid: if logged { d["mid"].as_u64().unwrap_or(0) } else { 0 },
            face: if logged { normalize_pic(d["face"].as_str().unwrap_or("")) } else { String::new() },
            level: if logged {
                d["level_info"]["current_level"].as_u64().unwrap_or(0) as u32
            } else {
                0
            },
        })
    }

    /// 供图片/媒体代理发起上游 GET；会附带 B 站 Referer 与 UA。
    pub async fn upstream_get(
        &self,
        url: &str,
        referer: &str,
        range: Option<&str>,
    ) -> Result<reqwest::Response, BiliError> {
        let mut req = self
            .http
            .get(url)
            .header(reqwest::header::REFERER, referer)
            .header(reqwest::header::ACCEPT, "*/*");
        if let Some(r) = range {
            req = req.header(reqwest::header::RANGE, r);
        }
        let resp = req.send().await?;
        if !resp.status().is_success() {
            return Err(BiliError::Api {
                code: resp.status().as_u16() as i64,
                message: format!("上游返回 HTTP {}", resp.status()),
            });
        }
        Ok(resp)
    }
}

// ---------------------------------------------------------------------------
// WBI 签名
// ---------------------------------------------------------------------------

pub fn mixin_key_for(img_key: &str, sub_key: &str) -> String {
    let raw = format!("{img_key}{sub_key}");
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(32);
    for &idx in WBI_MIXIN_TABLE.iter().take(32) {
        if let Some(&b) = bytes.get(idx) {
            out.push(b as char);
        }
    }
    out
}

fn wbi_encode(s: &str) -> String {
    // B 站 WBI 规则：过滤 !'()* 五个字符后做 URL 编码；下划线、点、连字符、波浪号属于 URL 非保留字符，
    // 必须保持原样，否则服务端按规范化查询串校验 w_rid 会失败（表现为 code=0 但结果为空）。
    const WBI_ESCAPE: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    let filtered: String = s
        .chars()
        .filter(|c| !matches!(c, '!' | '\'' | '(' | ')' | '*'))
        .collect();
    utf8_percent_encode(&filtered, WBI_ESCAPE).to_string()
}

/// 生成带 `wts` 与 `w_rid` 的查询串（按参数名排序）。
pub fn wbi_sign(params: &mut Vec<(String, String)>, mixin_key: &str, wts: i64) -> String {
    params.retain(|(k, _)| k != "wts" && k != "w_rid");
    params.push(("wts".into(), wts.to_string()));
    let sorted: BTreeMap<&str, &str> = params
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect::<BTreeMap<_, _>>();
    let query = sorted
        .iter()
        .map(|(k, v)| format!("{}={}", wbi_encode(k), wbi_encode(v)))
        .collect::<Vec<_>>()
        .join("&");
    let mut hasher = Md5::new();
    hasher.update(query.as_bytes());
    hasher.update(mixin_key.as_bytes());
    let digest = hasher.finalize();
    let mut w_rid = String::with_capacity(32);
    for b in digest {
        w_rid.push_str(&format!("{b:02x}"));
    }
    format!("{query}&w_rid={w_rid}")
}

// ---------------------------------------------------------------------------
// 分区时间与兜底解析
// ---------------------------------------------------------------------------

/// 把 Unix 时间戳转成北京时间（UTC+8）的 `YYYYMMDD`，用于 `newlist_rank` 的 time_from / time_to。
pub fn ymd_compact_utc8(ts: i64) -> String {
    let (y, m, d) = civil_from_days((ts + 8 * 3600).div_euclid(86_400));
    format!("{y:04}{m:02}{d:02}")
}

/// 解析北京时间格式的日期时间字符串（如 `2024-07-23 18:00:00`）为 Unix 时间戳。
pub fn parse_datetime_utc8(s: &str) -> Option<i64> {
    let s = s.trim();
    let mut parts = s.split(|c| c == ' ' || c == 'T');
    let date = parts.next()?;
    let time = parts.next().unwrap_or("00:00:00");
    let mut dp = date.split('-');
    let y: i64 = dp.next()?.parse().ok()?;
    let m: i64 = dp.next()?.parse().ok()?;
    let d: i64 = dp.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let mut tp = time.split(':');
    let hh: i64 = tp.next().unwrap_or("0").parse().ok()?;
    let mm: i64 = tp.next().unwrap_or("0").parse().ok()?;
    let ss: i64 = tp.next().unwrap_or("0").parse().ok()?;
    Some(days_from_civil(y, m, d) * 86_400 + hh * 3600 + mm * 60 + ss - 8 * 3600)
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn parse_pubdate(v: &Value) -> i64 {
    if let Some(n) = v["pubdate"].as_i64() {
        if n > 0 {
            return n;
        }
    }
    if let Some(n) = v["pubdate"].as_u64() {
        if n > 0 {
            return n as i64;
        }
    }
    if let Some(s) = v["pubdate"].as_str() {
        if let Some(ts) = parse_datetime_utc8(s) {
            return ts;
        }
    }
    let send = json_u64(v, "senddate");
    if send > 0 { send as i64 } else { 0 }
}

/// 用分区 tid 与二级分区名补齐卡片元数据（newlist_rank 结果本身不带 tid / tname）。
fn stamp_zone(cards: &mut [VideoCard], tid: u32, label: &str) {
    for c in cards {
        c.tid = tid;
        c.tname = label.to_string();
    }
}

/// B 站部分二级分区改过名：协议层使用 v1 标准名，父分区投稿流里的 tname 可能是新名字。
fn tname_aliases(label: &str) -> &'static [&'static str] {
    match label {
        "手办·模玩" => &["模玩·周边"],
        "野生技术协会" => &["野生技能协会"],
        "华语电影" => &["国产电影"],
        _ => &[],
    }
}

pub fn tname_matches(tname: &str, label: &str) -> bool {
    tname == label || tname_aliases(label).contains(&tname)
}

/// 从父主分区列表中筛出指定二级分区（按 tname 匹配，兼容改名别名）。
pub fn filter_by_tname(cards: Vec<VideoCard>, label: &str, limit: usize) -> Vec<VideoCard> {
    cards
        .into_iter()
        .filter(|c| tname_matches(&c.tname, label))
        .take(limit)
        .collect()
}

/// 旧版 `ranking/region` 返回数组；兼容标准结构与搜索结构两种字段。
fn parse_region_cards(data: &Value, tid: u32, label: &str) -> Vec<VideoCard> {
    let Some(items) = data.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for v in items {
        let source = if v.get("stat").is_some() || v.get("owner").is_some() {
            CardSource::Standard
        } else {
            CardSource::Search
        };
        let mut c = parse_card(v, source);
        if c.bvid.is_empty() {
            continue;
        }
        if c.tid == 0 {
            c.tid = tid;
        }
        if c.tname.is_empty() {
            c.tname = label.to_string();
        }
        out.push(c);
    }
    out
}

// ---------------------------------------------------------------------------
// JSON 解析
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CardSource {
    Standard,
    Search,
}

fn json_str(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn json_u64(v: &Value, key: &str) -> u64 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_u64().or_else(|| n.as_f64().map(|f| f.max(0.0) as u64)).unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

/// 解析 "12.3万" / "1.2亿" / "1387165" 之类的计数字符串。
pub fn parse_count_text(s: &str) -> u64 {
    let t = s.trim();
    if t.is_empty() {
        return 0;
    }
    let (num, mult) = if let Some(x) = t.strip_suffix('亿') {
        (x, 100_000_000.0)
    } else if let Some(x) = t.strip_suffix('万') {
        (x, 10_000.0)
    } else {
        (t, 1.0)
    };
    num.trim().parse::<f64>().map(|n| (n * mult).round() as u64).unwrap_or(0)
}

/// 解析 "12:34" / "189:9" / "1:02:03" 时长。
pub fn parse_duration_text(s: &str) -> u32 {
    let t = s.trim();
    if t.is_empty() {
        return 0;
    }
    let parts: Vec<&str> = t.split(':').collect();
    let mut secs: u64 = 0;
    for p in &parts {
        let n: u64 = p.trim().parse().unwrap_or(0);
        secs = secs.saturating_mul(60).saturating_add(n);
    }
    secs.min(u32::MAX as u64) as u32
}

fn parse_card(v: &Value, source: CardSource) -> VideoCard {
    let is_search = source == CardSource::Search;
    let title = strip_html(&json_str(v, "title"));
    let desc = if is_search {
        let d = json_str(v, "description");
        if d.trim().is_empty() {
            format!("UP：{}", json_str(v, "author"))
        } else {
            clean_desc(&strip_html(&d))
        }
    } else {
        clean_desc(&json_str(v, "desc"))
    };
    let (author, author_face, mid) = if is_search {
        let author = json_str(v, "author");
        (author, String::new(), json_u64(v, "mid"))
    } else {
        let owner = &v["owner"];
        let mut author = owner["name"].as_str().unwrap_or("").to_string();
        if author.is_empty() {
            author = json_str(v, "author");
        }
        let face = normalize_pic(owner["face"].as_str().unwrap_or(""));
        let mid = owner["mid"].as_u64().unwrap_or(0);
        (author, face, mid)
    };
    let duration = if is_search {
        parse_duration_text(&json_str(v, "duration"))
    } else {
        json_u64(v, "duration") as u32
    };
    let stat = &v["stat"];
    let (view, danmaku, like, reply, favorite, coin, share) = if is_search {
        (
            parse_count_text(&json_str(v, "play")),
            parse_count_text(&json_str(v, "video_review")),
            0,
            json_u64(v, "review"),
            parse_count_text(&json_str(v, "favorites")),
            0,
            0,
        )
    } else {
        (
            stat["view"].as_u64().unwrap_or(0),
            stat["danmaku"].as_u64().unwrap_or(0),
            stat["like"].as_u64().unwrap_or(0),
            stat["reply"].as_u64().unwrap_or(0),
            stat["favorite"].as_u64().unwrap_or(0),
            stat["coin"].as_u64().unwrap_or(0),
            stat["share"].as_u64().unwrap_or(0),
        )
    };
    let mut rcmd_reason = String::new();
    if let Some(s) = v["rcmd_reason"].as_str() {
        rcmd_reason = s.trim().to_string();
    } else if let Some(s) = v["rcmd_reason"]["content"].as_str() {
        rcmd_reason = s.trim().to_string();
    }
    if rcmd_reason.is_empty() {
        if is_search {
            let tag = json_str(v, "tag");
            rcmd_reason = tag.split(',').next().unwrap_or("").trim().to_string();
        } else {
            rcmd_reason = json_str(v, "tname");
        }
    }
    let cid = if is_search {
        None
    } else {
        v["cid"].as_u64().filter(|c| *c != 0)
    };
    let aid = {
        let a = json_u64(v, "aid");
        if a == 0 { json_u64(v, "id") } else { a }
    };
    let score = if is_search {
        json_u64(v, "rank_score") as u32
    } else {
        json_u64(v, "score") as u32
    };
    VideoCard {
        bvid: json_str(v, "bvid"),
        aid,
        cid,
        title: if title.is_empty() { "（无标题）".into() } else { title },
        desc,
        pic: normalize_pic(&json_str(v, "pic")),
        author: if author.is_empty() { "未知 UP 主".into() } else { author },
        author_face,
        mid,
        duration,
        pubdate: parse_pubdate(v),
        tid: json_u64(v, "tid") as u32,
        tname: json_str(v, "tname"),
        view,
        danmaku,
        like,
        reply,
        favorite,
        coin,
        share,
        rcmd_reason,
        score,
    }
}

fn parse_card_list(arr: Option<&Vec<Value>>, source: CardSource) -> Vec<VideoCard> {
    arr.map(|items| {
        items
            .iter()
            .map(|v| parse_card(v, source))
            .filter(|c| !c.bvid.is_empty())
            .collect()
    })
    .unwrap_or_default()
}

/// 给 B 站图床地址追加缩放参数（返回 JPEG 缩略图）。用于卡片与原生界面封面。
pub fn thumb_url(pic: &str, w: u32, h: u32) -> String {
    let base = pic.split('@').next().unwrap_or(pic);
    format!("{base}@{}w_{}h_1c.jpg", w, h)
}

/// 默认的卡片封面 URL（供展示/测试用说明性格式）。
pub fn pretty_stat(view: u64, danmaku: u64) -> String {
    format!("{} 播放 · {} 弹幕", format_count(view), format_count(danmaku))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wbi_mixin_key_matches_known_sample_shape() {
        let key = mixin_key_for(
            "7cd084941338484aae1ad9425b84077c",
            "4932caff0ff746eab6f01bf08b70ac45",
        );
        assert_eq!(key.len(), 32);
        // 固定输入下结果必须稳定，且与参考实现一致
        assert_eq!(key, "ea1db124af3c7062474693fa704f4ff8");
    }

    #[test]
    fn wbi_sign_is_sorted_and_stable() {
        let mut p = vec![
            ("search_type".into(), "video".into()),
            ("keyword".into(), "编程 (rust)!".into()),
            ("page".into(), "1".into()),
        ];
        let q1 = wbi_sign(&mut p, "ea1db124af3c7062474693fa704f4ff8", 1_700_000_000);
        let mut p2 = vec![
            ("page".into(), "1".into()),
            ("keyword".into(), "编程 (rust)!".into()),
            ("search_type".into(), "video".into()),
        ];
        let q2 = wbi_sign(&mut p2, "ea1db124af3c7062474693fa704f4ff8", 1_700_000_000);
        assert_eq!(q1, q2);
        assert!(q1.starts_with("keyword="));
        assert!(!q1.contains("%28") && !q1.contains("%29") && !q1.contains("%21"));
        // 分隔下划线属于 URL 非保留字符，必须保持原样，否则 B 站会判定签名无效并返回空结果
        assert!(q1.contains("search_type=video"));
        assert!(q1.contains("keyword=%E7%BC%96%E7%A8%8B%20rust"));
        assert!(q1.ends_with(&format!("wts=1700000000&w_rid={}", q1.rsplit("w_rid=").next().unwrap())));
        assert_eq!(q1.rsplit("w_rid=").next().unwrap().len(), 32);
    }

    #[test]
    fn count_text_parser() {
        assert_eq!(parse_count_text("1387165"), 1_387_165);
        assert_eq!(parse_count_text("1.2万"), 12_000);
        assert_eq!(parse_count_text("3亿"), 300_000_000);
        assert_eq!(parse_count_text(""), 0);
        assert_eq!(parse_count_text("abc"), 0);
    }

    #[test]
    fn duration_text_parser() {
        assert_eq!(parse_duration_text("189:9"), 189 * 60 + 9);
        assert_eq!(parse_duration_text("1:02:03"), 3723);
        assert_eq!(parse_duration_text("12:34"), 754);
        assert_eq!(parse_duration_text(""), 0);
    }

    #[test]
    fn parses_standard_card() {
        let v = json!({
            "bvid":"BV1xx411c7mD","aid":1234567890123u64,"cid":999,
            "title":"测试 <b>标题</b>","desc":"简介\n第二行",
            "pic":"http://i0.hdslb.com/bfs/archive/a.jpg",
            "owner":{"mid":42,"name":"测试UP","face":"//i1.hdslb.com/face.jpg"},
            "duration":582,"pubdate":1700000000,"tid":188,"tname":"数码",
            "stat":{"view":123456,"danmaku":789,"like":1000,"reply":10,"favorite":20,"coin":30,"share":40},
            "rcmd_reason":{"content":"百万播放"}
        });
        let c = parse_card(&v, CardSource::Standard);
        assert_eq!(c.bvid, "BV1xx411c7mD");
        assert_eq!(c.aid, 1234567890123);
        assert_eq!(c.cid, Some(999));
        assert_eq!(c.title, "测试 标题");
        assert_eq!(c.pic, "https://i0.hdslb.com/bfs/archive/a.jpg");
        assert_eq!(c.author, "测试UP");
        assert_eq!(c.author_face, "https://i1.hdslb.com/face.jpg");
        assert_eq!(c.view, 123456);
        assert_eq!(c.like, 1000);
        assert_eq!(c.rcmd_reason, "百万播放");
    }

    #[test]
    fn parses_search_card() {
        let v = json!({
            "bvid":"BV1yy411c7mE","aid":555,"title":"少儿<em class=\"keyword\">编程</em>入门",
            "description":"一段 <em>简介</em>","pic":"//i0.hdslb.com/bfs/archive/b.jpg",
            "author":"大龙编程","duration":"189:9","play":"138万","video_review":"1.2万",
            "favorites":"3.4万","tag":"编程,少儿","pubdate":1700000001
        });
        let c = parse_card(&v, CardSource::Search);
        assert_eq!(c.title, "少儿编程入门");
        assert_eq!(c.author, "大龙编程");
        assert_eq!(c.duration, 189 * 60 + 9);
        assert_eq!(c.view, 1_380_000);
        assert_eq!(c.danmaku, 12_000);
        assert_eq!(c.rcmd_reason, "编程");
        assert_eq!(c.aid, 555);
    }

    #[test]
    fn utc8_date_helpers() {
        // 2023-11-15 06:13:20（北京时间）
        assert_eq!(ymd_compact_utc8(1_700_000_000), "20231115");
        // UTC 跨年瞬间在北京时间已是 2024-01-01
        assert_eq!(ymd_compact_utc8(1_704_067_199), "20240101");
        assert_eq!(parse_datetime_utc8("2024-07-23 18:00:00"), Some(1_721_728_800));
        assert_eq!(parse_datetime_utc8("2024-07-23 00:00:00"), Some(1_721_664_000));
        assert_eq!(parse_datetime_utc8("坏数据"), None);
    }

    #[test]
    fn parses_newlist_rank_card() {
        // bilibili-API-collect newlist_rank 结果字段：play 为字符串、duration 为秒数、pubdate 为日期字符串
        let v = json!({
            "aid": 467239834, "bvid": "BV1zz411c7mF", "cid": 0,
            "title": "【<em>整活</em>】测试标题",
            "description": "简介 <b>高亮</b>",
            "pic": "//i0.hdslb.com/bfs/archive/c.jpg",
            "author": "某UP", "mid": 8899, "duration": 78,
            "play": "12.3万", "video_review": 456, "favorites": 789, "review": 12,
            "tag": "音乐,翻唱", "pubdate": "2024-07-23 18:00:00", "senddate": 1721728800,
            "rank_score": 1234
        });
        let mut c = parse_card(&v, CardSource::Search);
        assert_eq!(c.bvid, "BV1zz411c7mF");
        assert_eq!(c.aid, 467239834);
        assert_eq!(c.cid, None);
        assert_eq!(c.title, "【整活】测试标题");
        assert_eq!(c.author, "某UP");
        assert_eq!(c.mid, 8899);
        assert_eq!(c.duration, 78);
        assert_eq!(c.view, 123_000);
        assert_eq!(c.danmaku, 456);
        assert_eq!(c.reply, 12);
        assert_eq!(c.favorite, 789);
        assert_eq!(c.pubdate, 1_721_728_800);
        assert_eq!(c.score, 1234);
        assert_eq!(c.rcmd_reason, "音乐");
        // 分区信息由 stamp_zone 补齐，便于探索页展示二级分区名
        stamp_zone(std::slice::from_mut(&mut c), 24, "MAD·AMV");
        assert_eq!((c.tid, c.tname.as_str()), (24, "MAD·AMV"));
    }

    #[test]
    fn filters_parent_cards_by_tname() {
        let mk = |bvid: &str, tname: &str| {
            let mut c = parse_card(
                &json!({ "bvid": bvid, "title": "t", "owner": {"name": "u"}, "stat": {} }),
                CardSource::Standard,
            );
            c.tname = tname.into();
            c
        };
        let list = vec![mk("BV1a", "国产剧"), mk("BV1b", "海外剧"), mk("BV1c", "国产剧")];
        let got = filter_by_tname(list, "国产剧", 24);
        assert_eq!(got.iter().map(|c| c.bvid.as_str()).collect::<Vec<_>>(), vec!["BV1a", "BV1c"]);
        // 改名别名：手办·模玩 ← 模玩·周边；华语电影 ← 国产电影
        assert!(tname_matches("模玩·周边", "手办·模玩"));
        assert!(tname_matches("国产电影", "华语电影"));
        assert!(tname_matches("野生技能协会", "野生技术协会"));
        assert!(!tname_matches("欧美电影", "华语电影"));
    }

    #[test]
    fn thumb_url_builds_bili_resize_suffix() {
        assert_eq!(
            thumb_url("https://i0.hdslb.com/bfs/archive/a.jpg", 640, 360),
            "https://i0.hdslb.com/bfs/archive/a.jpg@640w_360h_1c.jpg"
        );
        assert_eq!(
            thumb_url("https://i0.hdslb.com/bfs/archive/a.jpg@100w_100h_1c.png", 320, 180),
            "https://i0.hdslb.com/bfs/archive/a.jpg@320w_180h_1c.jpg"
        );
    }
}