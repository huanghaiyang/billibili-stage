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
    AccountInfo, CommentItem, CommentsResponse, PlayInfo, QualityOption, RelatedResponse,
    SearchResponse, VideoCard, VideoDetail, VideoPage,
};
use crate::util::{clean_desc, format_count, normalize_pic, now_ts, strip_html};

pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const API_BASE: &str = "https://api.bilibili.com";
const WBI_MIXIN_TABLE: [usize; 64] = [
    46, 47, 18, 2, 53, 8, 23, 32, 15, 50, 10, 31, 58, 3, 45, 35, 27, 43, 5, 49, 33, 9, 42, 19, 29,
    28, 14, 39, 12, 38, 41, 13, 37, 48, 7, 16, 24, 55, 40, 61, 26, 17, 0, 1, 60, 51, 30, 4, 22, 25,
    54, 21, 56, 59, 6, 63, 57, 62, 11, 36, 20, 34, 44, 52,
];

#[derive(Debug, Clone, thiserror::Error)]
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
    /// 视频流代理专用：不设总超时（长视频分片流式转发超过 25 秒也不会被掐断），只限制连接与空闲读取。
    media_http: reqwest::Client,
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
        let media_http = reqwest::Client::builder()
            .user_agent(UA)
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::limited(6))
            .build()?;
        Ok(Self {
            http,
            media_http,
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

    /// 视频/音频流下载请求：附带 B 站 Referer、Origin 与当前 Cookie（用于带登录态的高清晰度 DASH 流）。
    pub async fn media_get(&self, url: &str) -> reqwest::RequestBuilder {
        let cookie = self.cookie_header().await;
        let mut req = self
            .media_http
            .get(url)
            .header("Referer", "https://www.bilibili.com/")
            .header("Origin", "https://www.bilibili.com");
        if !cookie.is_empty() {
            req = req.header("Cookie", cookie);
        }
        req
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

    /// 播放地址：先请求 `platform=html5` 的单文件 MP4（未登录 720P）。
    ///
    /// - 番剧 / 国创 / 电影 / 电视剧 / 纪录片等 PGC 稿件用 bvid 请求 `/x/player/playurl` 会返回 `-404 啥都木有`，
    ///   此时经 `view.redirect_url` 解析 `ep_id`，改走 `/pgc/player/web/playurl`（无 `fnval` 时返回带音轨的 MP4）。
    /// - 普通稿件若只下发 DASH/FLV（`durl` 为空），同样先退回不带 `fnval` 的 html5 单文件 MP4，最后才用 DASH 兜底。
    /// - 每段同时收集 `backup_url` 备用 CDN 地址，交给 `/api/media` 在首选 CDN 失败时重试。
    /// - `qn` 为期望清晰度（16/32/64/80/112/116/120/125/126/127；0 视为 80 自动），B 站会按当前登录态返回实际可得的最高画质。
    /// - 最后追加一次 PC 端 `fnval=4048` 元数据探测，把本视频完整清晰度目录与 HDR / 杜比视界 / 4K / 8K 标记写入 `qualities`。
    pub async fn playurl(&self, bvid: &str, cid: u64, qn: u32) -> Result<PlayInfo, BiliError> {
        let qn = if qn == 0 { 80 } else { qn.min(127) };
        let _ = self.ensure_session().await;
        let cookie = self.cookie_header().await;
        let logged_in = !self.sessdata.read().await.is_empty();

        let archive = self.archive_playurl(bvid, cid, qn, &cookie, logged_in).await;
        let mut result = if let Ok(info) = &archive {
            if !info.urls.is_empty() {
                Ok(info.clone())
            } else {
                self.playurl_pgc_fallback(bvid, cid, qn, &cookie, logged_in, &archive).await
            }
        } else {
            self.playurl_pgc_fallback(bvid, cid, qn, &cookie, logged_in, &archive).await
        };
        if let Ok(info) = &mut result {
            self.enrich_quality_catalog(bvid, cid, &cookie, info).await;
        }
        result
    }

    /// `playurl` 的 PGC 回退分支：`archive_playurl` 失败或无直链时按 `ep_id` 走 `/pgc/player/web/playurl`。
    async fn playurl_pgc_fallback(
        &self,
        bvid: &str,
        cid: u64,
        qn: u32,
        cookie: &str,
        logged_in: bool,
        archive: &Result<PlayInfo, BiliError>,
    ) -> Result<PlayInfo, BiliError> {
        // PGC 回退：view 接口的 redirect_url 指向 /bangumi/play/ep<id>
        let pgc_err = match self.ep_id_of(bvid, cookie).await {
            Some(ep_id) => match self.pgc_playurl(bvid, ep_id, cid, qn, cookie, logged_in).await {
                Ok(info) if !info.urls.is_empty() => return Ok(info),
                Ok(_) => None,
                Err(e) => Some(e),
            },
            None => None,
        };

        match archive {
            Ok(info) => Ok(info.clone()),
            Err(e) => {
                if matches!(&e, BiliError::Api { code: -404, .. }) {
                    if let Some(pe) = pgc_err {
                        return Err(pe);
                    }
                }
                Err(e.clone())
            }
        }
    }

    /// 请求 PC 端完整播放元数据（`fnval=4048`）：拿到 `support_formats`、`accept_quality`、
    /// DASH 视频/音频流以及杜比/FLAC 音轨信息。PGC 稿件改走 `/pgc/player/web/playurl`。
    async fn quality_probe_data(&self, bvid: &str, cid: u64, cookie: &str) -> Option<Value> {
        let url = format!(
            "{API_BASE}/x/player/playurl?bvid={}&cid={cid}&qn=127&fnval=4048&fnver=0&fourk=1&otype=json",
            urlencoding::encode(bvid)
        );
        if let Ok(v) = self.get_json_with_cookie(&url, cookie, "https://www.bilibili.com/").await {
            if v["code"].as_i64() == Some(0) {
                let data = v["data"].clone();
                if data.get("support_formats").is_some() || data.get("accept_quality").is_some() {
                    return Some(data);
                }
            }
        }
        if let Some(ep_id) = self.ep_id_of(bvid, cookie).await {
            let cid_part = if cid != 0 { format!("&cid={cid}") } else { String::new() };
            let u = format!(
                "{API_BASE}/pgc/player/web/playurl?ep_id={ep_id}{cid_part}&qn=127&fnval=4048&fnver=0&fourk=1&otype=json"
            );
            if let Ok(v) = self.get_json_with_cookie(&u, cookie, "https://www.bilibili.com/").await {
                if v["code"].as_i64() == Some(0) {
                    let data = v["result"].clone();
                    if data.get("support_formats").is_some() || data.get("accept_quality").is_some() {
                        return Some(data);
                    }
                }
            }
        }
        None
    }

    async fn enrich_quality_catalog(&self, bvid: &str, cid: u64, cookie: &str, info: &mut PlayInfo) {
        let probe = self.quality_probe_data(bvid, cid, cookie).await;
        let data = probe.unwrap_or(Value::Null);
        let (qualities, hdr, dolby_vision, dolby_audio, support_tags) =
            build_quality_catalog(&data, info);
        info.qualities = qualities;
        info.hdr = hdr;
        info.dolby_vision = dolby_vision;
        info.dolby_audio = dolby_audio;
        info.support_tags = support_tags;
    }

    /// 普通稿件播放地址（`/x/player/playurl`）。
    async fn archive_playurl(
        &self,
        bvid: &str,
        cid: u64,
        qn: u32,
        cookie: &str,
        logged_in: bool,
    ) -> Result<PlayInfo, BiliError> {
        let url = format!(
            "{API_BASE}/x/player/playurl?bvid={}&cid={cid}&qn={qn}&fnval=16&fnver=0&fourk=1&otype=json&platform=html5&high_quality=1",
            urlencoding::encode(bvid)
        );
        let v = self
            .get_json_with_cookie(&url, cookie, "https://www.bilibili.com/")
            .await?;
        let code = v["code"].as_i64().unwrap_or(-1);
        if code != 0 {
            return Err(BiliError::Api {
                code,
                message: friendly_api_message(code, v["message"].as_str().unwrap_or("获取播放地址失败")),
            });
        }
        let data = &v["data"];
        let info = build_playinfo(bvid, cid, data, logged_in);
        if !info.urls.is_empty() {
            return Ok(info);
        }
        // durl 为空（只下发 DASH / FLV）：退回不带 fnval 的 html5 单文件 MP4（带音轨）
        if let Some(fallback) = self.archive_mp4_fallback(bvid, cid, qn, cookie, logged_in).await {
            return Ok(fallback);
        }
        // 最后兜底：取 fnval=16 结果里的 DASH 视频流（可能无声）
        let mut dash = info;
        apply_dash_fallback(&mut dash, data, logged_in, qn);
        Ok(dash)
    }

    async fn archive_mp4_fallback(
        &self,
        bvid: &str,
        cid: u64,
        qn: u32,
        cookie: &str,
        logged_in: bool,
    ) -> Option<PlayInfo> {
        let url = format!(
            "{API_BASE}/x/player/playurl?bvid={}&cid={cid}&qn={qn}&platform=html5&high_quality=1",
            urlencoding::encode(bvid)
        );
        let v = self
            .get_json_with_cookie(&url, cookie, "https://www.bilibili.com/")
            .await
            .ok()?;
        if v["code"].as_i64() != Some(0) {
            return None;
        }
        let info = build_playinfo(bvid, cid, &v["data"], logged_in);
        (!info.urls.is_empty()).then_some(info)
    }

    /// 读取 `view.redirect_url` 并解析 PGC 剧集 id（仅当稿件确实指向 `/bangumi/play/ep...` 时返回）。
    async fn ep_id_of(&self, bvid: &str, cookie: &str) -> Option<u64> {
        let url = format!(
            "{API_BASE}/x/web-interface/view?bvid={}",
            urlencoding::encode(bvid)
        );
        let v = self
            .get_json_with_cookie(&url, cookie, "https://www.bilibili.com/")
            .await
            .ok()?;
        if v["code"].as_i64() != Some(0) {
            return None;
        }
        parse_ep_id(v["data"]["redirect_url"].as_str().unwrap_or(""))
    }

    /// PGC 稿件播放地址（`/pgc/player/web/playurl`）：先试 480P MP4，再退回不带 fnval 的 360P MP4，最后 DASH 兜底。
    async fn pgc_playurl(
        &self,
        bvid: &str,
        ep_id: u64,
        cid: u64,
        qn: u32,
        cookie: &str,
        logged_in: bool,
    ) -> Result<PlayInfo, BiliError> {
        let base = format!("{API_BASE}/pgc/player/web/playurl?ep_id={ep_id}");
        let cid_part = if cid != 0 {
            format!("&cid={cid}")
        } else {
            String::new()
        };

        let url = format!("{base}{cid_part}&qn={qn}&fnval=16&fnver=0&fourk=1&platform=html5&high_quality=1");
        let v = self
            .get_json_with_cookie(&url, cookie, "https://www.bilibili.com/")
            .await?;
        let code = v["code"].as_i64().unwrap_or(-1);
        if code != 0 {
            return Err(BiliError::Api {
                code,
                message: friendly_api_message(code, v["message"].as_str().unwrap_or("获取播放地址失败")),
            });
        }
        let result = &v["result"];
        let info = build_playinfo(bvid, cid, result, logged_in);
        if !info.urls.is_empty() {
            return Ok(info);
        }

        // 部分剧集在 fnval=16 下只给 DASH/flv480；不带 fnval 的 html5 请求会返回带音轨的单文件 MP4（360P）
        let url2 = format!("{base}{cid_part}&qn={qn}&platform=html5&high_quality=1");
        if let Ok(v2) = self
            .get_json_with_cookie(&url2, cookie, "https://www.bilibili.com/")
            .await
        {
            if v2["code"].as_i64() == Some(0) {
                let r2 = &v2["result"];
                let info2 = build_playinfo(bvid, cid, r2, logged_in);
                if !info2.urls.is_empty() {
                    return Ok(info2);
                }
            }
        }

        let mut dash = info;
        apply_dash_fallback(&mut dash, result, logged_in, qn);
        Ok(dash)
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
            .media_http
            .get(url)
            .header(reqwest::header::REFERER, referer)
            .header(reqwest::header::ACCEPT, "*/*")
            // 视频分片按原始字节透传，不允许中间层 gzip/br 压缩（会破坏 Content-Length 与 Range 语义）
            .header(reqwest::header::ACCEPT_ENCODING, "identity");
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

/// 从 PGC 重定向地址中提取剧集 id：`https://www.bilibili.com/bangumi/play/ep9416688?theme=movie` → `Some(9416688)`。
pub fn parse_ep_id(redirect_url: &str) -> Option<u64> {
    let marker = "/play/ep";
    let idx = redirect_url.find(marker)? + marker.len();
    let digits: String = redirect_url[idx..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

/// 把 B 站常见错误码转换成更明确的中文提示（其余保留上游原文）。
fn friendly_api_message(code: i64, raw: &str) -> String {
    match code {
        -404 => "视频不存在、已下架，或为无法匿名播放的受限内容".into(),
        -10403 => "该内容为大会员专享，当前登录态无权播放".into(),
        -412 => "请求被风控拦截（412），请稍后再试或在设置中填入 SESSDATA".into(),
        _ => raw.to_string(),
    }
}

fn is_preview_flag(data: &Value) -> bool {
    data["is_preview"].as_bool().unwrap_or(false) || data["is_preview"].as_i64() == Some(1)
}

/// 从 playurl 的 `data` / `result` 组装 `PlayInfo`：解析 `durl` 单文件分段（最多 3 段），同时收集 `backup_url` 备用源。
/// `is_preview=1`（大会员专享内容的匿名试看片段）时把时长改为试看片段实际长度，并在清晰度后标注「试看」。
fn build_playinfo(bvid: &str, cid: u64, data: &Value, logged_in: bool) -> PlayInfo {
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
    let mut backups: Vec<Vec<String>> = Vec::new();
    let mut segments = Vec::new();
    let mut size = 0u64;
    if let Some(durl) = data["durl"].as_array() {
        for seg in durl.iter().take(3) {
            if let Some(u) = seg["url"].as_str().filter(|s| !s.is_empty()) {
                urls.push(u.to_string());
                segments.push(seg["length"].as_f64().unwrap_or(0.0) / 1000.0);
                size += seg["size"].as_u64().unwrap_or(0);
                let list: Vec<String> = seg["backup_url"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().filter(|s| !s.is_empty()).map(str::to_string))
                            .take(4)
                            .collect()
                    })
                    .unwrap_or_default();
                backups.push(list);
            }
        }
    }

    let preview = is_preview_flag(data);
    let mut duration = (data["timelength"].as_f64().unwrap_or(0.0) / 1000.0).round() as u32;
    if preview {
        // 试看只下发前一小段（如 360 秒），总时长按实际可播放的片段长度计算
        let seg_sum: f64 = segments.iter().sum();
        if seg_sum > 0.5 {
            duration = seg_sum.round() as u32;
        }
    }

    let mut quality_label = quality_label_for(data, quality);
    if preview {
        quality_label.push_str(" · 试看");
    }

    PlayInfo {
        bvid: bvid.to_string(),
        cid,
        quality,
        quality_label,
        format: data["format"].as_str().unwrap_or("mp4").to_string(),
        duration,
        urls,
        segments,
        size,
        backups,
        accept_quality,
        accept_description,
        logged_in,
        qualities: Vec::new(),
        hdr: false,
        dolby_vision: false,
        dolby_audio: false,
        support_tags: Vec::new(),
        merged: false,
        merge: None,
        live: None,
    }
}

/// 下载计划中单个媒体流（视频 / 音频 / 单文件分段）的候选地址。
#[derive(Debug, Clone)]
pub struct DownloadStream {
    pub urls: Vec<String>,
    pub size: u64,
    pub bandwidth: u64,
    pub codecs: String,
}

#[derive(Debug, Clone)]
pub enum DownloadKind {
    /// 单文件 MP4（已含音轨，无需合流）；多段时顺序下载后拼接。
    Single { segments: Vec<DownloadStream> },
    /// DASH 分离流，需要 ffmpeg 合流为 MP4。
    Dash { video: DownloadStream, audio: DownloadStream },
}

/// 一次下载的实际解析结果（真实档位、直链、是否需要合流）。
#[derive(Debug, Clone)]
pub struct DownloadPlan {
    pub quality: u32,
    pub quality_label: String,
    pub kind: DownloadKind,
    pub hdr: bool,
    pub dolby_vision: bool,
    pub duration: u32,
    pub note: String,
}

/// 一次播放请求的解析结果：基础 `PlayInfo`（含完整清晰度目录）+ 真实选流计划。
/// 只探测一次 `fnval=4048` 元数据，供合流播放同时判断「该档位能否直接用单文件播放」与「是否走 DASH 合流」。
#[derive(Debug, Clone)]
pub struct PlaybackPlan {
    pub info: PlayInfo,
    pub plan: DownloadPlan,
}

#[derive(Debug, Clone)]
struct RawDashVideo {
    qn: u32,
    codecid: u32,
    codecs: String,
    urls: Vec<String>,
    bandwidth: u64,
    size: u64,
}

fn stream_urls_of(v: &Value) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    for key in ["baseUrl", "base_url"] {
        if let Some(u) = v[key].as_str().filter(|s| !s.is_empty()) {
            if !urls.iter().any(|x| x == u) {
                urls.push(u.to_string());
            }
        }
    }
    for key in ["backupUrl", "backup_url"] {
        if let Some(arr) = v[key].as_array() {
            for x in arr {
                if let Some(u) = x.as_str().filter(|s| !s.is_empty()) {
                    if !urls.iter().any(|x| x == u) {
                        urls.push(u.to_string());
                    }
                }
            }
        }
    }
    urls.truncate(4);
    urls
}

fn parse_dash_videos(probe: &Value) -> Vec<RawDashVideo> {
    let mut out: Vec<RawDashVideo> = Vec::new();
    if let Some(arr) = probe["dash"]["video"].as_array() {
        for v in arr {
            let qn = v["id"].as_u64().unwrap_or(0) as u32;
            if qn == 0 {
                continue;
            }
            let urls = stream_urls_of(v);
            if urls.is_empty() {
                continue;
            }
            out.push(RawDashVideo {
                qn,
                codecid: v["codecid"].as_u64().unwrap_or(0) as u32,
                codecs: v["codecs"].as_str().unwrap_or("").to_string(),
                urls,
                bandwidth: v["bandwidth"].as_u64().unwrap_or(0),
                size: v["size"].as_u64().unwrap_or(0),
            });
        }
    }
    out
}

fn parse_dash_audios(probe: &Value) -> Vec<DownloadStream> {
    let mut out: Vec<DownloadStream> = Vec::new();
    let mut push = |v: &Value| {
        let urls = stream_urls_of(v);
        if urls.is_empty() {
            return;
        }
        out.push(DownloadStream {
            urls,
            size: v["size"].as_u64().unwrap_or(0),
            bandwidth: v["bandwidth"].as_u64().unwrap_or(0),
            codecs: v["codecs"].as_str().unwrap_or("").to_string(),
        });
    };
    if let Some(arr) = probe["dash"]["audio"].as_array() {
        for a in arr {
            push(a);
        }
    }
    if let Some(arr) = probe["dash"]["dolby"]["audio"].as_array() {
        for a in arr {
            push(a);
        }
    }
    if probe["dash"]["flac"]["audio"].is_object() {
        push(&probe["dash"]["flac"]["audio"]);
    }
    out
}

/// 同档位多个编码时选择最合适的流：HDR / 杜比视界优先 HEVC / DV，其余优先 AVC 兼容性最好。
fn video_codec_rank(v: &RawDashVideo, target: u32) -> u8 {
    let c = v.codecs.to_ascii_lowercase();
    let is_dv = c.contains("dvh") || c.contains("dolby");
    let is_hevc = c.contains("hvc") || c.contains("hevc") || v.codecid == 12;
    let is_av1 = c.contains("av01") || v.codecid == 13;
    let is_avc = c.contains("avc1") || v.codecid == 7;
    if target == 125 || target == 126 {
        if is_dv {
            0
        } else if is_hevc {
            1
        } else if is_av1 {
            2
        } else {
            3
        }
    } else if target == 127 {
        if is_av1 {
            0
        } else if is_hevc {
            1
        } else if is_avc {
            2
        } else {
            3
        }
    } else if is_avc {
        0
    } else if is_hevc {
        1
    } else if is_av1 {
        2
    } else {
        3
    }
}

fn pick_dash_video(videos: &[RawDashVideo], target: u32, auto: bool) -> Option<RawDashVideo> {
    if videos.is_empty() {
        return None;
    }
    let mut qns: Vec<u32> = videos.iter().map(|v| v.qn).collect();
    qns.sort_unstable();
    qns.dedup();
    let chosen_qn = if auto {
        *qns.last()?
    } else if let Some(q) = qns.iter().rev().find(|q| **q <= target) {
        *q
    } else {
        *qns.first()?
    };
    let mut group: Vec<&RawDashVideo> = videos.iter().filter(|v| v.qn == chosen_qn).collect();
    group.sort_by_key(|v| (video_codec_rank(v, target), std::cmp::Reverse(v.bandwidth)));
    let best = group[0].clone();
    Some(best)
}

fn pick_dash_audio(audios: &[DownloadStream]) -> Option<DownloadStream> {
    if audios.is_empty() {
        return None;
    }
    let mut idx: Vec<usize> = (0..audios.len()).collect();
    let is_aac = |a: &DownloadStream| {
        let c = a.codecs.to_ascii_lowercase();
        c.contains("mp4a") || c.starts_with("aac")
    };
    idx.sort_by_key(|i| {
        let a = &audios[*i];
        (if is_aac(a) { 0u8 } else { 1u8 }, std::cmp::Reverse(a.bandwidth))
    });
    Some(audios[idx[0]].clone())
}

fn wish_distance(qn: u32, target: u32) -> (u8, u32) {
    if qn <= target {
        (0, target - qn)
    } else {
        (1, qn - target)
    }
}

impl BiliClient {
    /// 解析一次下载的真实计划：结合 html5 单文件直链与 PC 端 `fnval=4048` DASH 流，
    /// 按当前登录态选出最接近期望档位的可用流。
    ///
    /// - `auto=true`：自动取当前账号实际可得的最高档（单文件与 DASH 中取 qn 更高者）；
    /// - `auto=false`：优先精确命中 `wish_qn`，否则取不超过它的最高档，再没有则取最接近的高档；
    /// - `allow_dash=false`（未找到 ffmpeg）时只接受单文件直下，避免下载出无法合流的分离流。
    pub async fn download_plan(
        &self,
        bvid: &str,
        cid: u64,
        wish_qn: u32,
        auto: bool,
        allow_dash: bool,
    ) -> Result<DownloadPlan, BiliError> {
        let (_, plan) = self.plan_impl(bvid, cid, wish_qn, auto, allow_dash).await?;
        Ok(plan)
    }

    /// 播放用解析：与 `download_plan` 同一套选流逻辑（`allow_dash=true`），但同时返回带完整清晰度目录的基础
    /// `PlayInfo`，且整次解析只请求一次 `playurl` 与一次元数据探测。供 `/api/play?merge=1` 判断是否走后台合流播放。
    pub async fn playback_plan(
        &self,
        bvid: &str,
        cid: u64,
        wish_qn: u32,
        auto: bool,
    ) -> Result<PlaybackPlan, BiliError> {
        let (info, plan) = self.plan_impl(bvid, cid, wish_qn, auto, true).await?;
        Ok(PlaybackPlan { info, plan })
    }

    async fn plan_impl(
        &self,
        bvid: &str,
        cid: u64,
        wish_qn: u32,
        auto: bool,
        allow_dash: bool,
    ) -> Result<(PlayInfo, DownloadPlan), BiliError> {
        let _ = self.ensure_session().await;
        let cookie = self.cookie_header().await;
        let request_qn = if auto { 80 } else { wish_qn.clamp(16, 127) };
        let single_info = match self.playurl(bvid, cid, request_qn).await {
            Ok(info) => info,
            Err(e) if request_qn != 80 => self.playurl(bvid, cid, 80).await.map_err(|_| e)?,
            Err(e) => return Err(e),
        };
        let probe = self.quality_probe_data(bvid, cid, &cookie).await.unwrap_or(Value::Null);
        let (qualities, ..) = build_quality_catalog(&probe, &single_info);

        let single_ok = single_info.format != "dash" && !single_info.urls.is_empty();
        let single_q = single_ok.then_some(single_info.quality);
        let dash_videos = parse_dash_videos(&probe);
        let dash_audios = parse_dash_audios(&probe);
        let dash_sel = if allow_dash {
            pick_dash_video(&dash_videos, request_qn, auto)
        } else {
            None
        };
        let preview = single_info.quality_label.contains("试看");
        let catalog_of = |qn: u32| qualities.iter().find(|q| q.qn == qn).cloned();

        let mut note = String::new();
        let use_dash = match (single_q, dash_sel.as_ref()) {
            (_, None) => false,
            (None, Some(_)) => true,
            (Some(sq), Some(dv)) => {
                if auto {
                    dv.qn > sq
                } else if dv.qn == sq {
                    false
                } else {
                    wish_distance(dv.qn, request_qn) < wish_distance(sq, request_qn)
                }
            }
        };

        if use_dash {
            let dv = dash_sel.expect("dash selected");
            let Some(audio) = pick_dash_audio(&dash_audios) else {
                return Err(BiliError::Parse(
                    "该清晰度的 DASH 流没有可用音轨，无法合流；请选择其他清晰度".into(),
                ));
            };
            let cq = catalog_of(dv.qn);
            let mut label = cq
                .as_ref()
                .map(|q| q.label.clone())
                .unwrap_or_else(|| quality_label_for(&probe, dv.qn));
            if preview && !label.contains("试看") {
                label.push_str(" · 试看");
            }
            note.push_str("DASH 音视频合流");
            if !auto && dv.qn != request_qn {
                note.push_str(&format!(" · 所选档位不可得，实际 {}", qn_short(dv.qn)));
            }
            let duration = if single_info.duration > 0 {
                single_info.duration
            } else {
                let secs = probe["dash"]["duration"].as_f64().unwrap_or(0.0);
                secs.round() as u32
            };
            let video_stream = DownloadStream {
                urls: dv.urls.clone(),
                size: dv.size,
                bandwidth: dv.bandwidth,
                codecs: dv.codecs.clone(),
            };
            return Ok((
                single_info,
                DownloadPlan {
                    quality: dv.qn,
                    quality_label: label,
                    kind: DownloadKind::Dash {
                        video: video_stream,
                        audio,
                    },
                    hdr: cq.as_ref().map(|q| q.hdr).unwrap_or(false),
                    dolby_vision: cq.as_ref().map(|q| q.dolby_vision).unwrap_or(false),
                    duration,
                    note,
                },
            ));
        }

        // 单文件直下
        if single_ok {
            let qn = single_info.quality;
            let mut segments: Vec<DownloadStream> = Vec::new();
            let n = single_info.urls.len();
            for (i, url) in single_info.urls.iter().enumerate() {
                let mut urls = vec![url.clone()];
                if let Some(backups) = single_info.backups.get(i) {
                    for b in backups {
                        if !urls.iter().any(|x| x == b) {
                            urls.push(b.clone());
                        }
                    }
                }
                segments.push(DownloadStream {
                    urls,
                    size: if n == 1 { single_info.size } else { 0 },
                    bandwidth: 0,
                    codecs: "mp4".into(),
                });
            }
            if !auto && qn != request_qn {
                note.push_str("所选清晰度当前不可得，已下载实际可得档位");
            }
            if !allow_dash && !dash_videos.is_empty() && !auto {
                if !note.is_empty() {
                    note.push_str(" · ");
                }
                note.push_str("未检测到 ffmpeg，使用单文件直下（无法合流 DASH 高档位）");
            }
            let cq = catalog_of(qn);
            let plan = DownloadPlan {
                quality: qn,
                quality_label: single_info.quality_label.clone(),
                kind: DownloadKind::Single { segments },
                hdr: cq.as_ref().map(|q| q.hdr).unwrap_or(false),
                dolby_vision: cq.as_ref().map(|q| q.dolby_vision).unwrap_or(false),
                duration: single_info.duration,
                note,
            };
            return Ok((single_info, plan));
        }

        Err(BiliError::Parse(
            if !allow_dash && !dash_videos.is_empty() {
                "该清晰度仅提供 DASH 音视频流，需要 ffmpeg 合流；请安装 ffmpeg 或选择较低清晰度".into()
            } else {
                "当前登录态下没有可下载的视频流，请登录后重试或更换清晰度".into()
            },
        ))
    }
}

/// 依据 playurl 返回的 `accept_quality / accept_description` 取某档清晰度的展示名；缺席时用常见档位兜底。
pub(crate) fn quality_label_for(data: &Value, quality: u32) -> String {
    let accept_quality = data["accept_quality"].as_array();
    let accept_description = data["accept_description"].as_array();
    if let (Some(qs), Some(ds)) = (accept_quality, accept_description) {
        if let Some(label) = qs.iter().zip(ds.iter()).find_map(|(q, d)| {
            (q.as_u64().map(|n| n as u32) == Some(quality))
                .then(|| d.as_str().map(str::to_string))
                .flatten()
        }) {
            return label;
        }
    }
    match quality {
        16 => "流畅 360P".into(),
        32 => "清晰 480P".into(),
        64 => "高清 720P".into(),
        80 => "高清 1080P".into(),
        112 => "高清 1080P+".into(),
        116 => "高清 1080P60".into(),
        120 => "超清 4K".into(),
        125 => "真彩 HDR".into(),
        126 => "杜比视界".into(),
        127 => "8K 超高清".into(),
        _ => format!("画质 {quality}"),
    }
}

/// 清晰度编号的短名（用于菜单与徽标）。
pub fn qn_short(qn: u32) -> String {
    match qn {
        16 => "360P",
        32 => "480P",
        64 => "720P",
        80 => "1080P",
        112 => "1080P+",
        116 => "1080P60",
        120 => "4K",
        125 => "HDR",
        126 => "杜比视界",
        127 => "8K",
        other => return format!("qn{other}"),
    }
    .to_string()
}

fn qn_is_high_tier(qn: u32) -> bool {
    matches!(qn, 112 | 116 | 120 | 125 | 126 | 127)
}

/// 从句柄级清晰度编号 / 名称生成徽标（HDR、杜比视界、4K、60帧、高码率、8K）。
fn quality_tags(
    qn: u32,
    label: &str,
    format_label: &str,
    superscript: &str,
    codecs_lower: &[String],
    dolby_audio: bool,
) -> (Vec<String>, bool, bool, bool) {
    let text = format!("{label} {format_label} {superscript}").to_lowercase();
    let dolby_vision = qn == 126
        || codecs_lower.iter().any(|c| c.starts_with("dvh"))
        || text.contains("杜比视界");
    let hdr = qn == 125
        || (!dolby_vision && (text.contains("hdr") || text.contains("真彩")));
    let eight_k = qn == 127 || text.contains("8k");
    let mut tags: Vec<String> = Vec::new();
    if hdr {
        tags.push("HDR".into());
    }
    if dolby_vision {
        tags.push("杜比视界".into());
    }
    if eight_k {
        tags.push("8K".into());
    }
    if qn == 120 || text.contains("4k") {
        tags.push("4K".into());
    }
    if qn == 116 || text.contains("60帧") || text.contains("60fps") || text.contains("1080p60") {
        tags.push("60帧".into());
    }
    if qn == 112 || superscript.contains("高码率") || format_label.contains("高码率") {
        tags.push("高码率".into());
    }
    if dolby_audio && qn >= 112 {
        tags.push("杜比音效".into());
    }
    (tags, hdr, dolby_vision, eight_k)
}

/// 根据 PC 端 `fnval=4048` 探测数据 + 当前实际播放结果，组装完整清晰度目录。
///
/// - 完整目录来自 `support_formats`（退化为 `accept_quality / accept_description`），按 qn 降序；
/// - `playable` 表示当前登录态下现有播放链路能否直接播放（单文件 MP4 或 DASH 兜底）；
/// - `downloadable / needs_merge` 根据探测到的 DASH 视频流与单文件直链判断；
/// - 当前账号拿不到的档位保留在列表里，并标注「需登录 / 需大会员」。
fn build_quality_catalog(
    data: &Value,
    info: &PlayInfo,
) -> (Vec<QualityOption>, bool, bool, bool, Vec<String>) {
    use std::collections::HashSet;

    let accept_quality: Vec<u32> = data["accept_quality"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_u64().map(|n| n as u32)).collect())
        .unwrap_or_else(|| info.accept_quality.clone());
    let accept_description: Vec<String> = data["accept_description"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_else(|| info.accept_description.clone());
    let accept_label = |qn: u32| -> Option<String> {
        accept_quality
            .iter()
            .position(|q| *q == qn)
            .and_then(|i| accept_description.get(i))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };

    let mut formats: Vec<(u32, String, String, Vec<String>, String)> = Vec::new();
    if let Some(arr) = data["support_formats"].as_array() {
        for f in arr {
            let qn = f["quality"].as_u64().unwrap_or(0) as u32;
            if qn == 0 {
                continue;
            }
            let new_desc = f["new_description"].as_str().unwrap_or("").trim().to_string();
            let disp_desc = f["display_desc"].as_str().unwrap_or("").trim().to_string();
            let label = accept_label(qn)
                .or_else(|| (!new_desc.is_empty()).then(|| new_desc.clone()))
                .or_else(|| (!disp_desc.is_empty()).then(|| disp_desc.clone()))
                .unwrap_or_else(|| quality_label_for(data, qn));
            let sup = f["superscript"].as_str().unwrap_or("").trim().to_string();
            let codecs: Vec<String> = f["codecs"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            formats.push((qn, label, new_desc, codecs, sup));
        }
    }
    if formats.is_empty() {
        for (i, qn) in accept_quality.iter().enumerate() {
            let desc = accept_description.get(i).cloned().unwrap_or_default();
            let label = if desc.trim().is_empty() {
                quality_label_for(data, *qn)
            } else {
                desc
            };
            formats.push((*qn, label, String::new(), Vec::new(), String::new()));
        }
    }
    // 去重并按清晰度从高到低排序
    let mut seen: HashSet<u32> = HashSet::new();
    formats.retain(|(qn, ..)| seen.insert(*qn));
    if !formats.iter().any(|(qn, ..)| *qn == info.quality) && info.quality > 0 {
        formats.push((
            info.quality,
            quality_label_for(data, info.quality),
            String::new(),
            Vec::new(),
            String::new(),
        ));
    }
    formats.sort_by(|a, b| b.0.cmp(&a.0));

    let dash_ids: HashSet<u32> = data["dash"]["video"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| s["id"].as_u64().map(|n| n as u32))
                .collect()
        })
        .unwrap_or_default();
    // DASH 音轨是否可用（普通 AAC / 杜比音效 / FLAC 任一存在即可合流）
    let dash_has_audio = !parse_dash_audios(data).is_empty();
    let dolby_audio = data["dash"]["dolby"]["audio"]
        .as_array()
        .map(|a| !a.is_empty())
        .unwrap_or(false)
        || data["dash"]["flac"]["audio"].is_object()
        || data["dash"]["dolby"]["type"].as_u64().unwrap_or(0) > 0;

    let preview = info.quality_label.contains("试看");
    // 试看片段只会下发低清晰度（如 480P）：高于实际档位的 accept_quality 不能算可播，也不能直下
    let actual_playable: HashSet<u32> = info
        .accept_quality
        .iter()
        .copied()
        .filter(|q| !preview || *q <= info.quality)
        .chain(std::iter::once(info.quality))
        .collect();
    // 只有单文件（非 DASH）的 accept_quality 才代表可直下的 MP4 档位
    let single_set: HashSet<u32> = if info.format != "dash" && !info.urls.is_empty() {
        info.accept_quality
            .iter()
            .copied()
            .filter(|q| !preview || *q <= info.quality)
            .collect()
    } else {
        HashSet::new()
    };

    let mut qualities: Vec<QualityOption> = Vec::with_capacity(formats.len());
    let mut support_tags: Vec<String> = Vec::new();
    for (qn, label, format_label, codecs, sup) in formats {
        let codecs_lower: Vec<String> = codecs.iter().map(|c| c.to_ascii_lowercase()).collect();
        let (tags, hdr, dolby_vision, eight_k) =
            quality_tags(qn, &label, &format_label, &sup, &codecs_lower, dolby_audio);
        for t in &tags {
            if !support_tags.contains(t) {
                support_tags.push(t.clone());
            }
        }
        let playable = actual_playable.contains(&qn);
        let needs_merge = dash_ids.contains(&qn) && !single_set.contains(&qn);
        let downloadable = single_set.contains(&qn) || dash_ids.contains(&qn);
        // DASH 音视频齐全且不是试看片段里的越级档位 → 检测到 ffmpeg 时可由后台合流播放
        let merge_playable =
            needs_merge && downloadable && dash_has_audio && !(preview && qn > info.quality);
        let note = if !downloadable {
            if preview && qn > info.quality {
                "需大会员".into()
            } else if !info.logged_in {
                if qn_is_high_tier(qn) {
                    "需登录 · 大会员".into()
                } else {
                    "需登录".into()
                }
            } else if qn_is_high_tier(qn) {
                "需大会员".into()
            } else {
                "当前账号不可用".into()
            }
        } else if needs_merge {
            "需合流".into()
        } else {
            String::new()
        };
        let description = accept_label(qn).unwrap_or_else(|| label.clone());
        qualities.push(QualityOption {
            qn,
            label,
            short: qn_short(qn),
            description,
            format_label,
            superscript: sup,
            codecs,
            hdr,
            dolby_vision,
            eight_k,
            playable,
            downloadable,
            needs_merge,
            merge_playable,
            note,
            tags,
        });
    }
    if dolby_audio && !support_tags.iter().any(|t| t == "杜比音效") {
        support_tags.push("杜比音效".into());
    }
    let hdr = qualities.iter().any(|q| q.hdr);
    let dolby_vision = qualities.iter().any(|q| q.dolby_vision);
    (qualities, hdr, dolby_vision, dolby_audio, support_tags)
}

/// `durl` 为空时的最后兜底：从 DASH 流里挑一条 H.264（AVC，浏览器兼容性最好）视频流。
/// `prefer_qn` 为期望清晰度：优先不超过它的最高档，没有时再取最接近的高档；0 视为 80。
/// 该回退流不含音轨，会在清晰度标签后标注「无声」，并把 `quality` 更新成实际选中的档位。
fn apply_dash_fallback(info: &mut PlayInfo, data: &Value, logged_in: bool, prefer_qn: u32) -> bool {
    let Some(dash) = data.get("dash") else {
        return false;
    };
    let Some(videos) = dash["video"].as_array() else {
        return false;
    };
    let url_of = |s: &Value| {
        s["baseUrl"]
            .as_str()
            .or_else(|| s["base_url"].as_str())
            .filter(|u| !u.is_empty())
            .map(str::to_string)
    };
    let backups_of = |s: &Value| -> Vec<String> {
        s["backupUrl"]
            .as_array()
            .or_else(|| s["backup_url"].as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().filter(|u| !u.is_empty()).map(str::to_string))
                    .take(3)
                    .collect()
            })
            .unwrap_or_default()
    };

    // 先只考虑 AVC；若一条都没有（例如纯 HEVC 稿件），再退回任意编码
    let mut candidates: Vec<(u32, String, Vec<String>)> = Vec::new();
    for allow_any in [false, true] {
        for s in videos {
            let Some(u) = url_of(s) else { continue };
            let codec = s["codecid"].as_u64().unwrap_or(0) as u32;
            if !allow_any && codec != 7 {
                continue;
            }
            candidates.push((s["id"].as_u64().unwrap_or(0) as u32, u, backups_of(s)));
        }
        if !candidates.is_empty() {
            break;
        }
    }
    if candidates.is_empty() {
        return false;
    }
    let cap = if prefer_qn >= 16 { prefer_qn } else { 80 };
    candidates.sort_by_key(|(id, _, _)| {
        if *id <= cap {
            (0u8, cap - *id)
        } else {
            (1u8, *id - cap)
        }
    });
    let (chosen_id, url, backups) = candidates.remove(0);
    let dash_dur = dash["duration"].as_f64().unwrap_or(0.0);
    let duration = if dash_dur > 0.5 {
        dash_dur
    } else {
        (data["timelength"].as_f64().unwrap_or(0.0) / 1000.0).max(0.0)
    };
    info.urls = vec![url];
    info.backups = vec![backups];
    info.segments = vec![duration];
    info.duration = duration.round() as u32;
    info.format = "dash".into();
    info.logged_in = logged_in;
    info.quality = chosen_id;
    let mut label = quality_label_for(data, chosen_id);
    if is_preview_flag(data) {
        label.push_str(" · 试看");
    }
    label.push_str(" · 无声");
    info.quality_label = label;
    true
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
    fn parses_pgc_ep_id_from_redirect() {
        assert_eq!(
            parse_ep_id("https://www.bilibili.com/bangumi/play/ep9416688"),
            Some(9416688)
        );
        assert_eq!(
            parse_ep_id("https://www.bilibili.com/bangumi/play/ep343116?theme=movie"),
            Some(343116)
        );
        assert_eq!(parse_ep_id("https://www.bilibili.com/bangumi/play/ss12345"), None);
        assert_eq!(parse_ep_id("https://www.bilibili.com/bangumi/play/ep"), None);
        assert_eq!(parse_ep_id(""), None);
    }

    #[test]
    fn builds_playinfo_with_backups_and_preview() {
        let data = json!({
            "quality": 32,
            "format": "mp4",
            "timelength": 7221119,
            "is_preview": 1,
            "accept_quality": [32, 16],
            "accept_description": ["清晰 480P", "流畅 360P"],
            "durl": [{
                "url": "https://upos-sz-mirror01.bilivideo.com/a.mp4",
                "backup_url": [
                    "https://upos-sz-mirror02.bilivideo.com/a.mp4",
                    "https://upos-sz-mirror03.bilivideo.com/a.mp4"
                ],
                "length": 360193,
                "size": 20744969
            }]
        });
        let info = build_playinfo("BV1xk4y117vY", 575714386, &data, false);
        assert_eq!(info.urls.len(), 1);
        assert_eq!(info.backups[0].len(), 2);
        assert_eq!(info.segments, vec![360.193]);
        // 大会员试看片段：总时长按实际片段长度，清晰度标签带「试看」
        assert_eq!(info.duration, 360);
        assert_eq!(info.quality_label, "清晰 480P · 试看");
        assert!(!info.logged_in);

        // 完整剧集（无 backup_url、is_preview=0）：保留完整时长
        let full = json!({
            "quality": 16, "format": "mp4", "timelength": 2703764, "is_preview": 0,
            "durl": [{ "url": "https://upos-sz-mirrorbd.bilivideo.com/b.mp4", "length": 2703764, "size": 134801734 }]
        });
        let info = build_playinfo("BV1fBCCz7Ez1", 44409618552, &full, true);
        assert!(info.backups[0].is_empty());
        assert_eq!(info.duration, 2704);
        assert_eq!(info.quality_label, "流畅 360P");
        assert!(info.logged_in);
    }

    #[test]
    fn dash_fallback_prefers_avc_up_to_720p() {
        let data = json!({
            "timelength": 21012,
            "accept_quality": [80, 64, 32, 16],
            "accept_description": ["高清 1080P", "高清 720P", "清晰 480P", "流畅 360P"],
            "dash": {
                "duration": 21,
                "video": [
                    { "id": 80, "codecid": 12, "baseUrl": "https://cdn.example/hevc80.m4s" },
                    { "id": 112, "codecid": 7, "baseUrl": "https://cdn.example/avc112.m4s" },
                    {
                        "id": 64, "codecid": 7, "baseUrl": "https://cdn.example/avc64.m4s",
                        "backupUrl": ["https://cdn.example/avc64-b.m4s"]
                    },
                    { "id": 32, "codecid": 7, "baseUrl": "https://cdn.example/avc32.m4s" },
                    { "id": 16, "codecid": 7, "baseUrl": "https://cdn.example/avc16.m4s" }
                ]
            }
        });
        let mut info = PlayInfo {
            bvid: "BV1".into(),
            cid: 1,
            quality_label: "清晰 480P".into(),
            ..Default::default()
        };
        // 自动（qn=80）：在不高于 720P 的 AVC 流里选最高档
        assert!(apply_dash_fallback(&mut info, &data, false, 80));
        assert_eq!(info.urls, vec!["https://cdn.example/avc64.m4s"]);
        assert_eq!(info.backups, vec![vec!["https://cdn.example/avc64-b.m4s"]]);
        assert_eq!(info.segments, vec![21.0]);
        assert_eq!(info.duration, 21);
        assert_eq!(info.format, "dash");
        assert_eq!(info.quality, 64);
        assert_eq!(info.quality_label, "高清 720P · 无声");
        // 用户选 360P：优先取 360P 的 AVC 流，标签同步更新
        let mut low = PlayInfo::default();
        assert!(apply_dash_fallback(&mut low, &data, false, 16));
        assert_eq!(low.urls, vec!["https://cdn.example/avc16.m4s"]);
        assert_eq!(low.quality, 16);
        assert_eq!(low.quality_label, "流畅 360P · 无声");
        // 没有 dash 字段时不改动
        let mut untouched = PlayInfo::default();
        assert!(!apply_dash_fallback(&mut untouched, &json!({ "durl": [] }), false, 80));
        assert!(untouched.urls.is_empty());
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

    #[test]
    fn quality_catalog_lists_full_tiers_and_hdr_flags() {
        let data = json!({
            "accept_quality": [126, 120, 116, 80, 64, 32, 16],
            "accept_description": [
                "杜比视界", "超清 4K", "高清 1080P60", "高清 1080P",
                "高清 720P", "清晰 480P", "流畅 360P"
            ],
            "support_formats": [
                { "quality": 127, "new_description": "8K 超高清", "superscript": "", "codecs": ["av01.0.16.08"] },
                { "quality": 126, "new_description": "杜比视界", "superscript": "杜比", "codecs": ["dvh1.05.06"] },
                { "quality": 125, "new_description": "HDR 真彩", "superscript": "HDR", "codecs": ["hvc1.2.4"] },
                { "quality": 120, "new_description": "4K 超高清", "superscript": "4K", "codecs": ["avc1.640033"] },
                { "quality": 116, "new_description": "1080P 60帧", "superscript": "60帧", "codecs": ["avc1.64002a"] },
                { "quality": 112, "new_description": "1080P 高码率", "superscript": "高码率", "codecs": ["avc1.640032"] },
                { "quality": 80, "new_description": "1080P 高清", "superscript": "", "codecs": ["avc1.640032"] },
                { "quality": 64, "new_description": "720P 准高清", "superscript": "", "codecs": ["avc1.640028"] },
                { "quality": 32, "new_description": "480P 标清", "superscript": "", "codecs": ["avc1.64001f"] },
                { "quality": 16, "new_description": "360P 流畅", "superscript": "", "codecs": ["avc1.64001e"] }
            ],
            "dash": {
                "video": [
                    { "id": 32, "codecid": 7 },
                    { "id": 16, "codecid": 7 }
                ],
                "audio": [{ "id": 30280, "baseUrl": "https://cdn.example/a.m4s" }],
                "dolby": { "type": 1, "audio": [{ "id": 30250 }] },
                "flac": { "audio": null }
            }
        });
        // 当前实际播放走 html5 单文件：只拿到 720P / 360P
        let info = PlayInfo {
            bvid: "BV1".into(),
            cid: 1,
            quality: 64,
            quality_label: "高清 720P".into(),
            format: "mp4".into(),
            urls: vec!["https://cdn.example/720.mp4".into()],
            accept_quality: vec![64, 16],
            accept_description: vec!["高清 720P".into(), "流畅 360P".into()],
            logged_in: false,
            ..Default::default()
        };
        let (qualities, hdr, dolby_vision, dolby_audio, support_tags) =
            build_quality_catalog(&data, &info);
        // 完整目录：10 档全部列出，按 qn 降序，不因当前匿名只拿到 720P 而裁剪
        let qns: Vec<u32> = qualities.iter().map(|q| q.qn).collect();
        assert_eq!(qns, vec![127, 126, 125, 120, 116, 112, 80, 64, 32, 16]);
        assert!(hdr && dolby_vision && dolby_audio);
        for tag in ["HDR", "杜比视界", "8K", "4K", "60帧", "高码率", "杜比音效"] {
            assert!(support_tags.iter().any(|t| t == tag), "missing tag {tag}");
        }
        let q126 = qualities.iter().find(|q| q.qn == 126).unwrap();
        assert!(q126.dolby_vision && !q126.hdr);
        assert_eq!(q126.label, "杜比视界");
        assert_eq!(q126.short, "杜比视界");
        assert!(q126.tags.contains(&"杜比视界".to_string()));
        // HDR 真彩档位标 hdr，并带 HDR / 杜比音效徽标
        let q125 = qualities.iter().find(|q| q.qn == 125).unwrap();
        assert!(q125.hdr && !q125.dolby_vision);
        assert_eq!(q125.label, "HDR 真彩");
        assert!(q125.tags.contains(&"HDR".to_string()));
        let q120 = qualities.iter().find(|q| q.qn == 120).unwrap();
        assert_eq!(q120.label, "超清 4K");
        assert!(q120.tags.contains(&"4K".to_string()));
        let q116 = qualities.iter().find(|q| q.qn == 116).unwrap();
        assert!(q116.tags.contains(&"60帧".to_string()));
        let q112 = qualities.iter().find(|q| q.qn == 112).unwrap();
        assert!(q112.tags.contains(&"高码率".to_string()));
        // 720P 当前可播且可单文件直下；480P 只能走 DASH 需合流；1080P 匿名不可得
        let q64 = qualities.iter().find(|q| q.qn == 64).unwrap();
        assert!(q64.playable && q64.downloadable && !q64.needs_merge);
        assert_eq!(q64.note, "");
        let q32 = qualities.iter().find(|q| q.qn == 32).unwrap();
        // playable 仍表示旧链路能否直接播；merge_playable 表示 DASH 音视频齐备、检测到 ffmpeg 时可合流播放
        assert!(q32.downloadable && q32.needs_merge && !q32.playable && q32.merge_playable);
        assert_eq!(q32.note, "需合流");
        let q16 = qualities.iter().find(|q| q.qn == 16).unwrap();
        // 360P 同样在单文件 accept 列表里，不需要合流
        assert!(q16.playable && q16.downloadable && !q16.needs_merge && !q16.merge_playable);
        let q80 = qualities.iter().find(|q| q.qn == 80).unwrap();
        assert!(!q80.playable && !q80.downloadable && !q80.merge_playable);
        assert_eq!(q80.note, "需登录");
        let q120n = qualities.iter().find(|q| q.qn == 120).unwrap();
        assert!(!q120n.downloadable && !q120n.merge_playable);
        assert_eq!(q120n.note, "需登录 · 大会员");

        // 已登录 + 探测到 1080P DASH 流：1080P 变为可下载且需合流
        let mut logged = info.clone();
        logged.logged_in = true;
        let data2 = json!({
            "accept_quality": [126, 120, 80, 64, 32, 16],
            "accept_description": ["杜比视界", "超清 4K", "高清 1080P", "高清 720P", "清晰 480P", "流畅 360P"],
            "support_formats": [
                { "quality": 126, "new_description": "杜比视界", "codecs": ["dvh1.08.06"] },
                { "quality": 120, "new_description": "4K 超高清", "codecs": ["hev1.1.6.L153.90"] },
                { "quality": 80, "new_description": "1080P 高清", "codecs": ["avc1.640032"] },
                { "quality": 64, "new_description": "720P 准高清", "codecs": ["avc1.640028"] }
            ],
            "dash": {
                "video": [{ "id": 80, "codecid": 7 }, { "id": 32, "codecid": 7 }],
                "audio": [{ "id": 30280, "baseUrl": "https://cdn.example/a.m4s" }]
            }
        });
        let (q2, ..) = build_quality_catalog(&data2, &logged);
        let q80b = q2.iter().find(|q| q.qn == 80).unwrap();
        assert!(q80b.downloadable && q80b.needs_merge && !q80b.playable && q80b.merge_playable);
        assert_eq!(q80b.note, "需合流");
        let q120b = q2.iter().find(|q| q.qn == 120).unwrap();
        assert!(!q120b.merge_playable);
        assert_eq!(q120b.note, "需大会员");

        // 探测到 DASH 视频流但没有任何可用音轨：不能合流播放（仅能下载视频流）
        let no_audio = json!({
            "accept_quality": [64, 32],
            "accept_description": ["高清 720P", "清晰 480P"],
            "support_formats": [
                { "quality": 64, "new_description": "720P 准高清", "codecs": ["avc1.640028"] },
                { "quality": 32, "new_description": "480P 标清", "codecs": ["avc1.64001f"] }
            ],
            "dash": { "video": [{ "id": 32, "codecid": 7 }], "audio": [] }
        });
        let (q3, ..) = build_quality_catalog(&no_audio, &info);
        let q32_no_audio = q3.iter().find(|q| q.qn == 32).unwrap();
        assert!(q32_no_audio.needs_merge && q32_no_audio.downloadable);
        assert!(!q32_no_audio.merge_playable, "缺少音轨时不能标记为可合流播放");

        // 探测失败（data=null）：退化为实际 accept 列表，全部标记可播可下
        let (fallback, hdr, dv, ..) = build_quality_catalog(&Value::Null, &info);
        assert_eq!(fallback.iter().map(|q| q.qn).collect::<Vec<_>>(), vec![64, 16]);
        assert!(fallback.iter().all(|q| q.playable && q.downloadable));
        assert!(!hdr && !dv);
    }
}