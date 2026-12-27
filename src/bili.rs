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

    /// 排行榜（`ranking/v2`）。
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
        (author, String::new(), 0)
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
            0,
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
    VideoCard {
        bvid: json_str(v, "bvid"),
        aid: json_u64(v, "aid"),
        cid,
        title: if title.is_empty() { "（无标题）".into() } else { title },
        desc,
        pic: normalize_pic(&json_str(v, "pic")),
        author: if author.is_empty() { "未知 UP 主".into() } else { author },
        author_face,
        mid,
        duration,
        pubdate: v["pubdate"].as_i64().or_else(|| v["pubdate"].as_u64().map(|x| x as i64)).unwrap_or(0),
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
        score: json_u64(v, "score") as u32,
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