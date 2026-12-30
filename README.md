# BiliStage · 哔哩星幕

**用 Rust + CPUI + Vite + Three.js 实现的 3D 哔哩哔哩桌面客户端（Windows）**  
原生 CPU 渲染外壳负责掌控，独立的 WebView2 3D 舞台负责把 B 站视频搬进一座漂浮在星轨上的「曲面巨幕放映厅」。

![BiliStage 总览（探索模式）](shots/00-overview-explore.jpg)

> 关于总览图：WebView2 舞台是独立的原生子窗口，Windows 的 `PrintWindow` 捕获不到它的画面，因此总览图是**同尺寸的 CPUI 原生窗口截图 + 该区域内真实 3D 舞台截图**的拼接示意图（均为本机实拍）。两张原图分别见 [`shots/10-cpui-native-shell.png`](shots/10-cpui-native-shell.png) 与 [`shots/01-stage-explore.png`](shots/01-stage-explore.png)。

---

## 亮点

| 模块 | 能力 |
| --- | --- |
| **双层架构** | CPUI 原生壳（侧栏 / 顶栏 / 播放条 / 收藏 / 历史 / 搜索 / 设置）+ 独立 WebView2 舞台子进程（Vite + Three.js），二者通过本地 axum 服务的 WebSocket Hub 双向同步 |
| **3D 星轨画廊** | 星空电视主视觉、行星轨道、3D 环形展开的封面卡片、UnrealBloom 辉光、星云与星尘；左键旋转/滚轮切换/点击中央卡片进入放映厅 |
| **3D 曲面放映厅** | 视频贴图实时贴到带弧度的曲面巨幕上：自定义 GLSL（曲面弯曲、边缘霓虹、投影光束、浮尘粒子、底部倒影网格）+ Bloom；真实播放 B 站视频，支持暂停、拖动、音量、静音、曲屏/平面、沉浸、**真全屏**（独立网页版 `Fullscreen API` / CPUI 原生无边框全屏）、自动连播；顶部清晰度标签可点开**完整清晰度列表**（自动 / 4K / 1080P60 / 1080P / 720P / 480P / 360P 等全部可得档位，并逐项标注 `HDR`、`杜比视界`、`4K`、`8K`、`60帧`、`高码率`、`杜比音效`、是否可播（仅 DASH 提供的高清档位会标注「实时混流」并在检测到 ffmpeg 后可点击边下边混秒开）/ 需登录·大会员，当前实际档位单独高亮） |
| **视频下载到本地** | 放映厅顶部「下载」弹层与侧栏「下载管理」页：逐档选择清晰度（标注单文件可直接下载 / 需 ffmpeg DASH 音视频合流 / 需登录·大会员）、实时进度 / 速度 / 体积、取消、重试、打开位置、移除记录、两步确认删除本地文件；单文件 MP4 直接落盘，DASH 分离流用 ffmpeg 无损合流为带 `faststart` 的 MP4（音频不兼容时自动转 AAC）；支持 Range 续传、备用 CDN 回退与自定义下载目录 |
| **DASH 实时混流播放（v1.5，v1.6.1 加固）** | 只提供 DASH 分离音视频流的高清档位（480P、1080P60、4K、HDR 等）不再等整部视频下载合流完成才播：后端用 ffmpeg 边下边混为 fragmented MP4，经 `/api/live/<id>.mp4`（chunked）持续输出，同时写入 `data/merge/<id>.live.part`；前端用 MSE（`web/src/mse.ts`）边收边播，**约 1–2 秒起播**、顶部显示「实时混流」徽标与完整时长、支持拖动到未缓冲区域；ffmpeg 读完后无损 remux 为 faststart MP4 缓存（`data/merge/<id>.mp4`），再次打开直接经 `/api/merged/<id>.mp4`（Range）秒开；加载遮罩、清晰度菜单说明与「实时混流」标签同步更新；MSE 不支持该编码时自动回退为「正在合流…」进度等待，实时流失败/解码失败自动回退到单文件档位并提示（v1.4 的落盘合流缓存链路保留为回退与缓存复用）。**v1.6.1**：MSE 播放器加入流控与缓冲淘汰（前方缓冲 ≤30 秒、估算缓冲 ≤96 MiB，播放推进时回收旧缓冲，配额不足时动态降水位重试），修复 4K 等高码率档位起播即撑爆 SourceBuffer 配额并回退的问题；回退到单文件后高清档位不再被误标「仅下载可用（需 ffmpeg 合流播放）」，可直接再次点击重试实时混流 |
| **舞台炫光开关（v1.6）** | 可一键关闭 3D 舞台的炫光 / 辉光效果：停用 Exploration 星轨画廊与 3D 放映厅的 UnrealBloom 后处理及银幕 / 小电视背后的大光晕，保留粒子、光束、曲面屏、弹幕与画质档位，画面更干净、GPU 占用更低；三处可操作且同步持久化（`state.json` 的 `stage_glow`）：独立网页版与 CPUI 设置页「3D 舞台 → 舞台炫光」、3D 放映厅底部控制条「炫光 开 / 关」快捷按钮；关闭后即时生效（无需重载或切换画质），探索页与放映厅立即去掉光晕，刷新 / 重启后保持关闭状态（默认开启，旧 `state.json` 自动按开启处理） |
| **播放区零遮挡（v1.6.2）** | 放映厅浮尘粒子只分布在银幕四周的安全边带（左 / 右 / 上方 / 下方），不再随机横穿视频画面：按当前画幅把微尘排布在银幕投影包围盒之外，银幕作为最后一个透明物体绘制，并在微尘片元着色器里按每帧银幕 NDC 投影包围盒逐像素裁掉落入播放区的微尘；曲面 / 平面、窗口缩放、相机视差与画质档位切换下都不会有粒子盖住视频，同时保留银幕外围的粒子光场氛围 |
| **3D 弹幕层** | 抓取视频热门评论，用固定泳道在前景漂浮滚动；统一速度、字号自适应、防追尾、防重叠；支持完整弹幕设置（开关、不透明度、字号、速度、密度、显示区域），放映厅内与设置页均可调整并即时生效 |
| **原生 CPUI 控制台** | 纯 CPU 立即模式 GUI（`cpui 0.4.3`）：侧栏「内容分区 · 全部主分区」= 热门、全站排行 + 21 个主分区（带子分区的可展开 / 收起，共 128 个二级分区，当前项所在组自动展开）+ 我的收藏 / 观看历史 / 设置，顶栏搜索与刷新，底部播放条与舞台播放状态实时同步；Logo、封面占位与星空电视主视觉由 Canvas 手绘 |
| **B 站能力** | 全部分区（热门 / 全站排行 / 21 个主分区 / 128 个二级分区，多级降级拉取）、WBI 签名搜索（分页、标题高亮清理）、视频详情与分 P、HTML5 720P 播放地址（UGC 稿件与番剧 / 国创 / 电影 / 电视剧 / 纪录片等 PGC 内容均可解析）、相关推荐、热门评论；匿名指纹 `buvid3/buvid4` 与可选 `SESSDATA` |
| **本地媒体网关** | `/api/img` 图片缩放转码 + 内存缓存（失败自动回退原图）；`/api/media` 视频代理透传 `Range`（206 / Content-Range），自动尝试备用 CDN 直链并在直链过期时重新解析播放地址；`/api/live/<id>.mp4` 实时混流 fMP4 流式输出（chunked，配合前端 MSE）；`/api/merged/<id>.mp4` 合流成片本地 Range 流式播放；WebView2 与浏览器可直接拖动进度 |
| **本地持久化** | 收藏、观看历史（最多 60 条、续播进度）、设置（3D 舞台画质 / 舞台炫光 / 自动旋转 / 视频清晰度 / 弹幕开关与不透明度、字号、速度、密度、显示区域 / 下载目录 / 音量 / SESSDATA）写入 `state.json`，下载任务队列写入 `downloads.json`；退出重启后仍在 |
| **独立网页版** | `bili-stage --web` 只启动本地服务，浏览器访问 `http://127.0.0.1:{port}/?standalone=1`，获得完整 3D 舞台 + 内置 Web 外壳（搜索 / 收藏 / 历史 / 设置面板） |
| **单文件分发** | `build.rs` 把 Vite 构建产物内嵌进 exe，发布目录只需 `bili-stage.exe`；所有运行数据落在自身目录（`data/ logs/ tmp/`），不写 C 盘临时目录 |

---

## 截图

| 探索模式：3D 星轨画廊 | 放映厅：3D 曲面巨幕 + 弹幕 |
| --- | --- |
| ![舞台-探索](shots/01-stage-explore.png) | ![舞台-放映厅](shots/02-stage-cinema.png) |

| CPUI 原生壳：设置页 | CPUI 原生壳：搜索页（WBI 真实结果） |
| --- | --- |
| ![设置](shots/03-cpui-settings.png) | ![搜索](shots/04-cpui-search.png) |

| CPUI 原生壳：观看历史（进度续播） | CPUI 原生壳：我的收藏 |
| --- | --- |
| ![历史](shots/05-cpui-history.png) | ![收藏](shots/06-cpui-favorites.png) |

| 独立网页版：探索 | 独立网页版：设置面板 |
| --- | --- |
| ![网页版-探索](shots/07-standalone-explore.png) | ![网页版-设置](shots/08-standalone-settings.png) |

![独立网页版：搜索面板](shots/09-standalone-search.png)

**全部分区（v1.1）**

| 独立网页版：动画组展开 → 选中二级分区「手办·模玩」 | 独立网页版：主分区「电视剧」自动展开二级分区 |
| --- | --- |
| ![全部分区-网页版](shots/11-zones-standalone.jpg) | ![二级分区](shots/12-zones-tv-subzones.jpg) |

| CPUI 原生壳：全部分区侧栏（深链 `sub-24`，动画组展开、MAD·AMV 高亮） |
| --- |
| ![CPUI 全部分区](shots/13-zones-cpui-shell.jpg) |

**画质调整与弹幕设置（v1.2）**

| 放映厅：清晰度下拉菜单（标注当前实际档位） | 切换 360P 生效 + 弹幕设置面板（上半屏 / 密集 / 50%） |
| --- | --- |
| ![清晰度菜单](shots/15-quality-menu.png) | ![360P 与弹幕设置](shots/16-quality-360-danmaku-panel.png) |

| 独立网页版：设置 → 播放与弹幕 | 独立网页版：弹幕不透明度 / 字号 / 速度 / 密度选中态 |
| --- | --- |
| ![网页版设置-播放与弹幕](shots/17-standalone-settings-playback.png) | ![网页版设置-弹幕细节](shots/18-standalone-settings-danmaku.png) |

| CPUI 原生壳：设置页「播放与弹幕」卡片 |
| --- |
| ![CPUI 播放与弹幕设置](shots/19-cpui-settings-playback.png) |

**完整清晰度列表 / 真全屏 / 视频下载（v1.3）**

| 放映厅：完整清晰度列表（HDR / 4K / 60帧 徽标与权限提示） | 放映厅：下载弹层（逐档选择清晰度与实时进度） |
| --- | --- |
| ![HDR 清晰度列表](shots/21-hdr-quality-menu.png) | ![下载面板](shots/24-download-panel-done.png) |

| 独立网页版：下载管理页 | CPUI 原生壳：下载管理页（任务卡片 / 成片文件 / 打开位置） |
| --- | --- |
| ![网页版下载管理](shots/26-standalone-downloads.png) | ![CPUI 下载管理](shots/29-cpui-downloads.png) |

| 独立网页版：真全屏放映厅 |
| --- |
| ![真全屏](shots/25-fullscreen-cinema.png) |

> CPUI 截图为 `PrintWindow` 实拍，右侧 3D 舞台是独立 WebView2 子窗口，截图中为黑色属正常现象（见「已知限制」）。

**合流播放 DASH 高清档位（v1.4）**

| 放映厅：正在合流 480P（加载遮罩进度条 + 顶部「合流」徽标） | 放映厅：480P 合流成片在 3D 曲面巨幕播放 |
| --- | --- |
| ![正在合流](shots/31-merge-loading.png) | ![合流播放](shots/32-merge-playing.png) |

| 清晰度菜单：480P 标注「合流」与说明，高档位仍按权限禁用 |
| --- |
| ![合流清晰度菜单](shots/33-merge-quality-menu.png) |

**DASH 实时混流播放（v1.5）**

| 放映厅：正在实时混流（边下边混加载遮罩 + 顶部「实时混流」徽标） | 放映厅：1 秒级起播，播放条已显示全片时长 05:08 |
| --- | --- |
| ![实时混流加载](shots/34-live-loading.png) | ![实时混流播放](shots/35-live-playing.png) |

| 放映厅：实时混流播放中拖动到 03:21（MSE 缓冲/寻址全片） | 缓存封装完成后重开同清晰度：命中 /api/merged 从 02:01 续播（顶部「合流」徽标） |
| --- | --- |
| ![实时混流拖动](shots/36-live-seek.png) | ![缓存重开](shots/37-live-cache-reopen.png) |

**舞台炫光开关（v1.6）**

| 独立网页版设置 → 3D 舞台：舞台炫光（开启，辉光 + 光晕） | 舞台炫光关闭（开关即时生效并写入 state.json） |
| --- | --- |
| ![设置-炫光开](shots/40-glow-settings-on.png) | ![设置-炫光关](shots/41-glow-settings-off.png) |

| 星轨画廊：炫光开启（Bloom 辉光 + 小电视背后光晕） | 星轨画廊：关闭炫光（无 Bloom / 无背光晕，画面更干净） |
| --- | --- |
| ![画廊-炫光开](shots/39-glow-on-explore.png) | ![画廊-炫光关](shots/42-glow-off-explore.png) |

| 放映厅：炫光关闭（480P 实时混流播放中，底部「炫光 关」） | 放映厅：点底部「炫光」即时开启，辉光与银幕光晕恢复 |
| --- | --- |
| ![放映厅-炫光关](shots/43-glow-off-cinema.png) | ![放映厅-炫光开](shots/44-glow-on-cinema.png) |

**实时混流流控修复（v1.6.1）**

| 放映厅：4K 实时混流边下边混播放（19 Mbps / 308 秒，流控后稳定起播与长播） | 清晰度菜单：4K 当前实际，实时混流可点 |
| --- | --- |
| ![4K 实时混流播放](shots/45-4k-live-playing.png) | ![4K 清晰度菜单](shots/46-4k-quality-menu.png) |

| 回退到 720P 单文件后：4K / HDR / 480P 仍可点「实时混流」，不再误标「需 ffmpeg」 |
| --- |
| ![回退后清晰度菜单](shots/47-quality-menu-after-fallback.png) |

**放映厅粒子不遮挡播放区（v1.6.2）**

| 曲面银幕：480P 播放中，微尘只在银幕左右 / 下方边带飘浮，播放区干净 | 切到平面银幕：粒子仍只在银幕外围，不盖住视频 |
| --- | --- |
| ![曲面银幕-播放区无粒子遮挡](shots/48-cinema-clean-curved.png) | ![平面银幕-播放区无粒子遮挡](shots/49-cinema-clean-flat.png) |

---

## 快速开始

### 直接运行发布版

1. 解压 `dist/BiliStage-1.6.2-win64.zip` 到任意目录（例如 `D:\Apps\BiliStage`）。
2. 双击 `bili-stage.exe`。首次启动会在 exe 同级创建 `data\`、`logs\`、`tmp\`。
3. 环境要求：Windows 10 1809+ / Windows 11 x64、**WebView2 Runtime**（Win11 自带；Win10 可安装 Evergreen Runtime）。
4. 需要联网访问 B 站公开 Web 接口与视频 CDN。

> 首次启动若 Windows Defender 提示未知发布者，是因为本地构建的 exe 没有代码签名，选择「仍要运行」即可。

### 从源码构建

前置：Rust ≥ 1.89（edition 2024）、Node.js ≥ 20（开发使用 v22）、PowerShell 7。

```powershell
# 一键：Vite 构建 → cargo test --lib → cargo build --release → dist 打包与 zip
pwsh -File scripts\build.ps1
```

产物：

- `target\release\bili-stage.exe`（约 10 MB，已内嵌 `web\dist` 与图标）
- `dist\BiliStage\`（`bili-stage.exe` + `README.md` + `LICENSE`，以及运行期 `data\ logs\ tmp\`）
- `dist\BiliStage-1.6.2-win64.zip`（压缩包内仅含 exe、README、LICENSE）

> `scripts\build.ps1` 打包时只替换 `dist\BiliStage\` 内的 `bili-stage.exe / README.md / LICENSE`，保留同级 `data\ logs\ tmp\`（收藏、历史、设置与登录态）不被打包或清空。

脚本会自动把 `TEMP/TMP`、npm 缓存与 Cargo target 目录都指向项目内，**不会向 C 盘写临时文件**。

---

## 使用说明

### 1. 原生壳（CPUI 主窗口）

- **侧栏**：发现 3D、3D 放映厅（带「播放中」徽标）、**内容分区 · 全部主分区**（热门、全站排行 + 21 个主分区；带二级分区的主分区右侧有「展开 / 收起」按钮，点主分区本身也会选中并展开；展开后二级分区缩进显示，如 动画 → MAD·AMV / MMD·3D / 同人·手书 / 配音 / 手办·模玩 / 特摄 / 动漫杂谈 / 综合）、**下载管理**（有下载任务时显示数量徽标）、我的收藏、观看历史、设置。底部显示 `3D 舞台在线 / WebView2 · Vite · Three.js`。
- **顶栏**：当前页面标题与副标题、搜索框（回车或点「搜索」调用 WBI 搜索）、`3D 舞台在线` 状态、`刷新`、`真全屏`、`沉浸 3D`。
- **播放条**：当前视频封面与标题、UP 主与清晰度、上一首 / 暂停播放 / 下一首、进度条与时间、收藏（♥）、**下载当前视频**、**真全屏**、在浏览器打开当前视频、沉浸 3D。舞台播放时，暂停、进度、时长、视频切换、收藏状态都会实时回传到这条播放条。
- **真全屏**：在放映厅（或探索页）点「真全屏」或按 `F11`，CPUI 切换到原生无边框全屏，舞台 WebView2 铺满整个屏幕（`layout=0,0,0,0`）；按 `F11` / `Esc`、或点画面右上角「退出全屏」按钮恢复窗口。
- **页面切换**：离开「发现 3D / 3D 放映厅」进入搜索、下载管理、收藏、历史、设置时，舞台会自动暂停并隐藏；返回时从上次进度继续播放。

### 2. 3D 星轨画廊（探索模式）

- 鼠标左键拖拽旋转星轨转盘，滚轮 / `←` `→` 切换卡片，`Enter` / `Space` 或点击中央卡片 / 「进入 3D 放映厅」进入放映厅。
- 静止 5 秒后自动把下一张卡片转到中央（可在设置中关闭「自动环绕星轨」）。
- 「换一批」重新拉取当前分区；切换分区会重新加载对应热门/排行榜数据。

### 3. 内容分区（支持全部分区）

- 覆盖 B 站 v1 全量分区表：**23 个主入口**（`popular` 热门、`all` 全站排行 + 21 个主分区：动画、番剧、国创、音乐、舞蹈、游戏、知识、科技、运动、汽车、生活、美食、动物圈、鬼畜、时尚、资讯、娱乐、影视、纪录片、电影、电视剧）与 **128 个二级分区**（id 为 `sub-<tid>`，如 `sub-24` MAD·AMV、`sub-210` 手办·模玩、`sub-185` 国产剧）。CPUI 原生壳与独立网页版的侧栏都由 `/api/categories` 动态生成，版本升级后分区变化无需改前端。
- 二级分区的数据拉取按以下降级链自动选择（全部走 B 站公开接口）：
  1. 分区近期热门 `newlist_rank`（近 7 天，不足 12 条再试近 30 天）；
  2. 二级分区最新投稿 `newlist` + 父主分区热门池（`ranking/v2` 100 条 + `newlist` 50 条）按分区名 `tname` 过滤（兼容 B 站改名：手办·模玩←模玩·周边、野生技术协会←野生技能协会、华语电影←国产电影）；
  3. 取条目更多的结果；仍为空时退回旧接口 `ranking/region`。
- 主分区优先 `ranking/v2`；番剧（13）、国创（167）、资讯（202）没有排行榜，自动走 `newlist_rank` → `newlist` 最新投稿。
- 若某分区暂时没有可展示的视频（例如 B 站限流），舞台会显示明确的空态提示「该分区暂时没有可展示的视频，换一个分区试试」，空结果不写入缓存，稍后重试或切换分区即可恢复。
- 启动深链：`BILISTAGE_START_CATEGORY=sub-24`（或 `sports`、`tv` 等）可直接打开对应主分区 / 二级分区并自动展开所属分组。

### 4. 3D 曲面放映厅

- 点击封面进入后自动解析并播放（默认 `auto`：匿名优先 720P 单文件 MP4，经本地 `/api/media` 代理；已登录时会在单文件与 DASH 档位中取清晰度更高者，最高档可能触发合流播放）。
- 支持全部分区的可播放内容：普通 UGC 稿件走 `/x/player/playurl`；番剧、国创、电影、电视剧、纪录片等 PGC 稿件会自动通过详情接口识别 `ep_id` 并改走 `/pgc/player/web/playurl`，此前返回「-404 啥都木有」的 PGC 视频现在可以正常播放（见 `shots/14-pgc-play-standalone.jpg`）。
- **完整清晰度列表与 HDR 探测**：打开放映厅后，后端会额外探测当前稿件的完整清晰度目录（`dash.video` / `dash.audio` / `support_formats`），顶部清晰度菜单按清晰度降序列出所有档位：自动、8K、杜比视界、HDR、4K、1080P60 / 1080P+ / 1080P、720P、480P、360P 等。每个档位带能力徽标（`HDR`、`杜比视界`、`4K`、`8K`、`60帧`、`高码率`、`杜比音效`），并如实标注状态：可播放、当前实际、需登录、需大会员、需安装 ffmpeg、当前不可播放。点击可播放档位即重新解析并切换；PGC 试看稿件的高档位若超出匿名试看权限，会标记为禁用并注明原因。
- **合流 / 实时混流播放（v1.4 / v1.5 / v1.6.1）**：只提供 DASH 分离音视频流的档位（如匿名 480P，登录后的 1080P60 / 4K / HDR）在检测到本机 ffmpeg 时可以直接点击播放。**v1.5 起默认边下边混实时起播**：后端用 ffmpeg 把视频流与音频流实时混为 fragmented MP4，经 `/api/live/<id>.mp4`（chunked）持续输出并同时写入 `data/merge/<id>.live.part`，前端用 MSE（`web/src/mse.ts`）边收边喂给 `<video>`，加载遮罩显示「正在实时混流…」，顶部清晰度徽标显示「实时混流」，**约 1–2 秒即可起播**；播放条提前显示完整片长，可拖动到任意时间点（未缓冲时浏览器等待数据追上来）。**v1.6.1 流控**：播放器只向前缓冲约 30 秒、估算缓冲不超过 96 MiB，超过上限就暂停拉取与追加（HTTP 背压，数据仍保留在 `live.part` 里不丢），播放推进时自动回收播放点 12 秒前的旧缓冲；遇到 `QuotaExceededError` 先回收旧缓冲并下调水位，必要时等播放推进后重试，不再因 4K 等高码率档位（实测 4K 约 744 MB / 19 Mbps）起播阶段灌满 SourceBuffer 而直接失败。ffmpeg 读完后自动无损 remux 为带 `faststart` 的本地 MP4（`data/merge/<id>.mp4`），再次打开直接命中 `/api/merged/<id>.mp4`（Range 206/416）秒开，顶部徽标变为「合流」并支持原生拖动/续播。清晰度菜单中可合流的档位显示「实时混流」标签，说明为「实时混流播放（边下边混，首次自动缓存）」；未检测到 ffmpeg 时这些档位保持禁用并注明「需安装 ffmpeg 才能合流播放（仍可下载）」，单文件档位与默认 `auto` 不受影响。若 WebView2/浏览器 MSE 不支持该编码（如部分 HEVC/HDR/杜比视界），自动沿用旧链路（遮罩显示「正在合流 清晰 480P」与细进度条、阶段、已下载 / 总体积与速度，封装完成后播放）；若实时流中断、合流任务失败或成片在播放器内无法解码，则自动回退到单文件清晰度（`auto`，不修改你保存的清晰度偏好）并 toast 提示。**v1.6.1 起回退后菜单不会把高清档位锁死或误报缺 ffmpeg**：只要本机检测到 ffmpeg，这些档位仍可点击再次尝试实时混流（保存的偏好本来就是该档位时也会重试，而不是被当作「已是当前档位」忽略）；顶部档位徽标（HDR / 杜比视界）只跟随当前实际档位，不再把整部稿件的 HDR 聚合标记误显到 720P 等非 HDR 档位上。
- **舞台炫光开关（v1.6）**：想看清屏幕、不被银幕边缘的辉光晃眼时，可在三处关闭「炫光」：① 放映厅底部控制条的「炫光 开 / 关」按钮（播放或全屏中随手点一下即时生效，toast 提示「舞台炫光已关闭 / 已开启」）；② 独立网页版「设置 → 3D 舞台 → 舞台炫光」；③ CPUI 设置页「3D 舞台 → 舞台炫光」。关闭后同时停用探索页与放映厅的 UnrealBloom 后处理、以及小电视 / 银幕背后的大光晕平面，**画质档位、粒子、投影光束、曲面屏与弹幕均不受影响**；再打开即恢复。状态写入 `state.json` 的 `stage_glow`（默认 `true`，旧版 state.json 自动按开启补齐），CPUI 与独立网页版实时同步，刷新或重启后保持。
- **粒子不遮挡播放区（v1.6.2）**：放映厅的浮尘粒子只会在银幕四周的边缘 / 背景飘浮（左、右、上方、下方安全边带，随画幅自动重排），播放区（银幕内的视频画面）不会出现任何粒子光斑；曲面银幕与平面银幕、切换画质档位、窗口缩放或轻微相机视差均保持有效。粒子、光束与地面反射网格仍保留，舞台氛围不会消失。
- **画质调整**：顶部信息栏的清晰度按钮（当前档位 + HDR/杜比视界/实时混流/合流 徽标）点开完整列表；切换后保留当前播放进度自动重新解析视频流。设置页「播放与弹幕 → 视频清晰度」可修改全局默认偏好（自动 / 1080P / 720P / 480P / 360P）。
- **视频下载**：放映厅顶部「下载」按钮打开下载弹层：选择「自动（最高可下）」或某个清晰度档位（显示「单文件 MP4 直下」「DASH 音视频合流」「需登录·大会员」等说明），点「开始下载」。支持 **单文件 MP4 直接落盘** 与 **DASH 分离音视频流 + ffmpeg 合流**（优先 `-c copy -movflags +faststart` 无损封装，音频不兼容时自动把音轨转 AAC）；带进度条、实时速度与已下载 / 总体积、取消、重试、打开位置、移除记录、删除本地文件。下载任务由后端持久化到 `data/downloads.json`，应用重启后仍在，中断的任务会标记为失败可重试；下载管理页在侧栏「下载管理」中，支持批量查看与打开下载文件夹。ffmpeg 会自动在 exe 同级与祖先目录（以及 `BILISTAGE_FFMPEG` 指定的路径）探测，未找到时仍可下载单文件 MP4，并在界面给出黄色提示。
- **弹幕设置**：底部播放条弹幕按钮旁的齿轮按钮打开弹幕设置面板：弹幕开关、不透明度（50% / 70% / 85% / 100%）、字号（小 / 中 / 大 / 特大）、速度（慢 / 标准 / 快）、密度（稀疏 / 标准 / 密集）、显示区域（全屏 / 上半屏），全部即时生效并持久化；设置页「播放与弹幕」与 CPUI 设置页有同样选项。
- **真全屏**：按 `F` 或点右上角全屏按钮进入真全屏（独立网页版调用浏览器 Fullscreen API 并隐藏外壳，CPUI 由原生壳切换无边框全屏并把舞台铺满屏幕）；`Esc` 先关闭菜单/面板，再退出全屏，再退出沉浸，最后返回星轨画廊。
- 进度会周期性回传到后端并写入观看历史，下次「继续播放」从上次位置接着看。
- 播放结束会按队列自动连播（队列来自进入放映厅时的列表）；不可播放的视频会 toast 提示并自动跳到下一个。
- 快捷键：

| 按键 | 作用 |
| --- | --- |
| `Space` | 播放 / 暂停 |
| `←` / `→` | 快退 / 快进 5 秒 |
| `↑` / `↓` | 音量 +5% / -5% |
| `M` | 静音切换 |
| `C` | 曲面屏 / 平面屏切换 |
| `D` | 弹幕开 / 关 |
| `F` | 进入 / 退出真全屏（独立网页版调用 Fullscreen API；CPUI 内向原生壳发 `request_fullscreen` 切无边框全屏） |
| `I` | 进入 / 退出沉浸 3D |
| `F11`（CPUI） | 进入 / 退出真全屏（原生壳快捷键） |
| `Esc` | 关闭弹层 / 清晰度菜单 / 弹幕设置面板 / 下载弹层；否则退出真全屏；再退出沉浸；最后返回星轨画廊 |

- 进入沉浸模式时 CPUI 把舞台窗口扩展到整个主窗口客户区；按 `Esc` 或点舞台右上角「退出沉浸」恢复。

### 5. 原生页面

- **搜索**：顶栏输入关键词，WBI 签名分页（每页 20 条），显示约结果总数与页码，可翻页、直接「3D 播放」。
- **我的收藏 / 观看历史**：卡片显示真实封面、UP、播放/弹幕统计、分区、进度；支持「3D 播放 / 继续播放」、单项删除与两步确认清空。
- **下载管理**：列出全部下载任务（封面、标题、UP 主、BV 号、清晰度与 HDR / 杜比视界 / DASH 合流 / 自动标签、进度条、已下载 / 总体积与速度、错误信息、成片文件名），支持取消 / 重试 / 打开位置 / 移除记录 / 两步确认删除本地文件；顶部显示 ffmpeg 就绪状态、当前保存目录与「打开下载文件夹」。
- **设置**：账号登录态（SESSDATA 输入 / 清除，只显示尾号）、3D 舞台（渲染画质 极致/均衡/省电、**舞台炫光开关**、自动环绕星轨、重载 3D 舞台、在浏览器打开 3D 网页版）、播放与弹幕（视频清晰度、弹幕开关 / 不透明度 / 字号 / 速度 / 密度 / 显示区域）、**下载与本地文件**（自定义下载保存目录、恢复默认、打开当前目录、ffmpeg 状态）与关于信息。CPUI 原生设置页与独立网页版的设置面板提供同一套选项，修改后即时同步到 3D 舞台并写入 `state.json`。

### 6. 独立网页版（无需 CPUI 窗口）

```powershell
# 只启动本地服务
.\target\release\bili-stage.exe --web --port 17860
# 浏览器打开：
#   http://127.0.0.1:17860/?standalone=1
```

网页版包含完整的 3D 舞台（与客户端内完全同源）和一套内置的星空玻璃拟态外壳：侧栏导航、顶栏搜索、播放条、搜索/收藏/历史/设置面板，与桌面客户端共享同一份后端状态和缓存。

---

## 架构总览

```
┌──────────────────────────────────────────────────────────────────────────┐
│                        bili-stage.exe（主进程）                            │
│                                                                          │
│  ┌────────────────────────┐   UiEvent (mpsc)   ┌──────────────────────┐  │
│  │  CPUI 原生壳（CPU 渲染） │ ◄──────────────── │  Backend (Arc<Backend>)│  │
│  │  winit 窗口 1380×860    │ ────────────────► │  · BiliClient (reqwest│  │
│  │  ui.rs / app.rs         │  hub.send(JSON)   │    + WBI + Cookie)    │  │
│  │  侧栏/顶栏/播放条/页面    │                   │  · StateStore 持久化   │  │
│  └───────────┬────────────┘                   │  · 缓存 / 图片缩放      │  │
│              │ 启动子进程 + layout.txt           │  · axum HTTP + WS Hub │  │
│              │ 对齐舞台窗口 + 转发 --owner        └──────────┬───────────┘  │
│  ┌───────────▼────────────┐                               │ 127.0.0.1:随机端口
│  │ stage-host（子进程）     │                               │              │
│  │ 无边框 winit + wry/      │                               │              │
│  │ WebView2；按主窗口客户区  │                               │              │
│  │ 减 insets 对齐舞台矩形    │                               │              │
│  └───────────┬────────────┘                               │              │
└──────────────┼────────────────────────────────────────────┼──────────────┘
               │ 加载 http://127.0.0.1:{port}/?embed=1      │
               ▼                                            ▼
        ┌────────────────────────────────────────────────────────────┐
        │  Vite + Three.js 3D 舞台（WebGL2 / EffectComposer / Bloom）  │
        │  StageApp：ExploreScene · CinemaScene · Overlay · Danmaku    │
        │  通过 WebSocket /ws 收发协议消息；REST 拉取 feed/search/state  │
        └────────────────────────────────────────────────────────────┘
```

- **CPUI 原生壳**：`cpui 0.4.3` 纯 CPU 立即模式 GUI，自己绘制所有原生控件、图标与手绘封面占位；`app.rs` 持有状态机（路由、队列、收藏、历史、搜索、设置）并与后端和舞台通信。
- **3D 舞台**：独立子进程避免 CPUI 与 WebView2 事件循环互相阻塞；舞台窗口由主窗口拥有（`--owner <hwnd>`），`stage_host.rs` 读取 `layout.txt` 的 insets 并换算 DPI 后把 WebView2 精确覆盖到主窗口客户区的舞台区域。
- **本地服务**：axum 同时托管 REST API、`/ws` 与静态前端；静态资源在 debug 下优先磁盘 `web/dist`（配合 Vite HMR），release 下使用 `build.rs` 内嵌的 `EMBEDDED_ASSETS`。
- **状态同步**：收藏、历史、设置由后端 `state.json` 统一持久化；舞台播放状态经 WS 广播给 CPUI；CPUI 的按钮则把 `open_video` / `command` / `layout` / `settings` 消息经 `hub.send` 广播给舞台。

更详细的设计与模块说明见 [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)，完整 REST/WS 协议见 [`docs/API.md`](docs/API.md)。

---

## 命令行参数与环境变量

```
bili-stage                       启动桌面客户端（CPUI 原生壳 + 3D 舞台）
bili-stage --web [--port N]      只启动本地服务（默认端口 17860，0 表示系统分配）
bili-stage --stage-host --owner <hwnd> --port <port> --data-dir <dir> [--title ...] [--devtools]
                                 内部使用：3D 舞台 WebView2 宿主子进程
bili-stage --help                显示帮助
```

| 环境变量 | 说明 |
| --- | --- |
| `BILISTAGE_DATA_DIR` | 覆盖数据目录（默认：debug 为 `.runtime/data`；release 为 exe 同级 `data`） |
| `BILISTAGE_WEB_DIST` | 显式指定磁盘前端目录（release 下也会优先使用它，方便替换皮肤/调试前端） |
| `BILISTAGE_START_ROUTE` | 启动时直达某页：`explore` / `watch` / `search` / `favorites` / `history` / `downloads` / `settings`（QA/截图用） |
| `BILISTAGE_FFMPEG` | 指定 `ffmpeg.exe` 的路径（未设置时自动在 exe 同级与祖先目录探测，如 `D:\ffmpeg-…\bin\ffmpeg.exe`）；合流播放与 DASH 下载都会使用它 |
| `BILISTAGE_MERGE_CACHE_MB` | 合流播放缓存 `data/merge/` 的体积上限（单位 MiB，默认 `2048`；超出后按修改时间淘汰最旧的成片，实时混流 `.live.part` 不计入并在完成后 45 秒自动清理） |
| `BILISTAGE_START_CATEGORY` | 启动时直达某主分区或二级分区（如 `sports`、`tv`、`sub-24`、`sub-210`），自动展开所属分组（QA/深链用） |
| `BILISTAGE_START_QUERY` | 配合 `BILISTAGE_START_ROUTE=search` 指定初始关键词（默认「原神」） |
| `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` | 传给 WebView2 的附加参数，例如 `--remote-debugging-port=9229` 便于 CDP 调试 |
| `BILISTAGE_BACKEND` | 仅 Vite 开发服务器使用：反代目标（默认 `http://127.0.0.1:17860`） |

数据目录结构（debug 为 `.runtime/`，release 为 exe 同级）：

```
data/
  state.json      收藏、历史、设置（含 SESSDATA 与 download_dir，明文保存，请勿分享给他人）
  downloads.json  下载任务队列（状态、清晰度、进度、成片路径、错误信息）
  downloads/      默认视频下载目录（可在设置中改成任意本地目录）
  merge/          实时混流与合流播放缓存（<id>.live.part 实时 fMP4 缓冲，<id>.mp4 封装后的 faststart 成片，可随时删除）
  layout.txt      舞台窗口边距（CPUI 写入，stage-host 读取）
  webview2/       WebView2 用户数据目录（登录态、缓存）
logs/
  app.log          主进程日志（本次端口、错误）
  stage-host.log   舞台子进程 stderr
tmp/             WebView2 与运行期临时文件（合流临时文件也在此，完成后自动清理）
```

---

## 项目结构

```
bili-stage/
├─ Cargo.toml / Cargo.lock / build.rs        # Rust 工程与资源内嵌/图标构建脚本
├─ assets/                                   # 应用图标 (ico/png)
├─ src/
│  ├─ main.rs        入口：日志、CLI、数据目录、启动 CPUI 或 --web / --stage-host
│  ├─ app.rs         CPUI 应用状态机：路由、队列、收藏、历史、搜索、设置、舞台消息桥接
│  ├─ ui.rs          CPUI 界面：侧栏、顶栏、播放条、各原生页面、Canvas 手绘
│  ├─ protocol.rs    REST/WS 共享数据结构与全量内容分区表（23 主入口 + 128 二级分区）
│  ├─ bili.rs        B 站 Web API 客户端：WBI 签名、Cookie、playurl、评论、相关推荐…
│  ├─ backend.rs     Backend：缓存、状态、设置、图片缩放、Hub 广播、UiEvent
│  ├─ download.rs    下载管理器：任务队列持久化、Range 续传、ffmpeg DASH 合流、进度广播
│  ├─ merge.rs       实时混流与合流缓存管理器：ffmpeg 边下边混 fMP4 并逐块落盘、live-stream 尾随读取、封装 faststart 缓存、进度查询与淘汰
│  ├─ server.rs      axum 路由：REST、/ws、/api/img、/api/media(Range)、/api/live/{name}(实时 fMP4)、/api/merge/{id}、/api/merged/{name}(Range)、/api/downloads*、静态资源
│  ├─ stage.rs       主进程侧舞台管理器：启动/停止 stage-host、环境与日志
│  └─ stage_host.rs  子进程：无边框 winit + wry(WebView2)，DPI 对齐主窗口舞台矩形（真全屏时铺满整屏）
├─ web/
│  ├─ index.html / vite.config.ts / tsconfig.json / package.json
│  └─ src/
│     ├─ app.ts      StageApp 总控：模式切换、WS 协议、数据流、快捷键、toast
│     ├─ three/
│     │  ├─ engine.ts        WebGLRenderer + EffectComposer + Bloom + 画质档位/自适应
│     │  ├─ common.ts        贴图加载、封面圆角、星尘、渐变等共享工具
│     │  ├─ ExploreScene.ts  3D 星轨画廊（电视主视觉、轨道、卡片、星云）
│     │  └─ CinemaScene.ts   3D 曲面放映厅（曲面巨幕 Shader、光束、倒影、视频播放、MSE 实时混流接入）
│     ├─ mse.ts               MSE 实时混流播放器（单 SourceBuffer 追加 fMP4、缓冲流控/配额回收/背压）
│     ├─ ui/
│     │  ├─ overlay.ts       舞台叠加层（标题、清晰度完整列表、下载弹层、真全屏/沉浸按钮、进度条、音量、弹幕面板、炫光快捷开关）
│     │  └─ shell.ts         独立网页版外框（侧栏含下载管理、搜索、收藏、历史、下载管理页、设置面板）
│     ├─ danmaku.ts          3D 弹幕控制器（泳道、字号、防追尾）
│     ├─ api.ts / types.ts / icons.ts / main.ts / styles.css
│     └─ dist/               Vite 构建输出（被 build.rs 内嵌进 exe）
├─ scripts/
│  ├─ build.ps1   一键构建：前端 → 测试 → release → dist/zip
│  ├─ dev.ps1     开发模式：--web 后端 + Vite HMR（浏览器体验独立网页版）
│  └─ run.ps1     启动桌面客户端 / 发布版 / --web 模式（可直达指定页面）
├─ docs/
│  ├─ ARCHITECTURE.md  架构、渲染管线与关键实现说明
│  └─ API.md           REST 与 WebSocket 协议参考
├─ shots/         本机真实截图（README / 文档引用）
├─ dist/          打包产物（BiliStage\ 与 BiliStage-1.6.2-win64.zip）
├─ .runtime/      仅开发期：data / logs / tmp / npm-cache / webview2（已 gitignore）
└─ README.md / LICENSE
```

---

## 开发与测试

```powershell
# 1) 安装前端依赖 + 构建（产物在 web\dist，被 build.rs 内嵌）
cd web; npm ci; npm run build

# 2) Rust 单元测试（WBI 签名、URL 编码、状态存储、协议、Hub 连接边界等）
cargo test --lib

# 3) debug 构建并启动桌面客户端（数据目录 .runtime\data）
pwsh -File scripts\run.ps1

# 4) 开发模式：Rust --web + Vite HMR，浏览器打开独立网页版
pwsh -File scripts\dev.ps1

# 5) 发布打包
pwsh -File scripts\build.ps1
```

注意：

- `build.rs` 监听的是 `web/dist` 目录本身；若只替换了 `web/dist/assets` 内同名文件导致 Cargo 没触发重编，执行 `cargo clean -p bili-stage` 或 `cargo build --release` 前 touch `web/dist` 即可。
- 仓库默认不跟踪 `web/dist` 与 `dist/`；克隆后先 `npm run build` 再 `cargo build`（内嵌资源表在无 `web/dist` 时为空，运行时仍有磁盘前端回退）。
- 没有 Rust 工具链时直接运行 `dist\BiliStage-1.6.2-win64.zip` 里的 exe 即可。

---

## 数据与隐私

- 收藏、历史、设置只保存在本机数据目录的 `state.json`，不上传任何自建服务器；没有遥测与账号体系。
- 填入的 `SESSDATA` 以**明文**存放在 `state.json` 中，仅用于向 `*.bilibili.com` 发起请求时附带 Cookie；REST `/api/settings` 与 `/api/state` 只返回 `sessdata_set` 与尾号 6 位。共享机器上建议不要保存，或使用后点「清除」。
- 应用只允许通过 `/api/img`、`/api/media` 代理白名单内的 B 站/CDN 域名（`hdslb.com`、`bilibili.com`、`bilivideo.com`、`bilivideo.cn`、`biliapi.net`、`biliapi.com`、`akamaized.net`、`szbdyd.com`、`biliimg.com` 及其子域，仅 http/https），避免被当成任意 URL 代理。
- 本地服务监听 `127.0.0.1` 随机端口；`--web` 默认监听 `127.0.0.1:17860`。

---

## 已知限制与排错

- **清晰度与合流 / 实时混流播放**：默认单文件 MP4 仍走 `platform=html5&high_quality=1`（匿名实测 360P ↔ 720P 切换真实生效）；**清晰度菜单里的完整档位来自 `/api/play` 附带的 `qualities` 目录**（后端对同一稿件额外探测 `dash.video / dash.audio / support_formats`，即使接口没有返回视频地址也能如实列出）。其中 `playable` 表示当前登录态下能否直接播放（v1.5 起：在 `/api/play?merge=1` 且检测到 ffmpeg 时，仅 DASH 提供的高清档位通过实时混流/自动合流也可播），`merge_playable` 表示该档位是否具备合流播放条件（DASH 有视频流且有音轨、非试看越权），`downloadable` 表示可从 DASH / durl 取到流用于下载，`needs_merge` 表示需 ffmpeg 合流，`need_login` / `need_vip` 表示需登录或大会员，`note` 给出「需登录」「需大会员」「实时混流播放（边下边混，首次自动缓存）」「需安装 ffmpeg 才能合流播放（仍可下载）」等中文说明。匿名 UGC 通常最高 720P 单文件且 `dash` 只有 480P 及以下（480P 可实时混流播放），1080P+ / 4K / HDR / 杜比视界多为需登录或需大会员的高档位（列表里会展示为禁用态并标注原因）；插入已登录且有权观看的 `SESSDATA` 后，高清档位与对应的单文件 / DASH 流会按上游实际返回解锁。完整 PGC 剧集匿名通常只能拿到 360P 试看，超出匿名试看权限的高档位会标「需大会员」，不会出现点了没反应的情况。
- **实时混流与合流缓存**：实时混流要求本机有 `ffmpeg.exe`（`BILISTAGE_FFMPEG` 或自动探测），并且运行环境支持 `MediaSource.isTypeSupported(mime)`（如 `video/mp4; codecs="avc1.64001F,mp4a.40.2"`）；若 WebView2/浏览器不支持该编码，自动回退为旧链路等待完整封装后再经 `/api/merged/` 播放。实时混流按顺序流式传输，首次播放某档位依赖当前网速，但无需等待整部视频下载完成；拖动到尚未缓冲的时间点会等待流追上。**v1.6.1 起 MSE 播放器自带流控**：前方最多缓冲约 30 秒且估算缓冲上限 96 MiB，超限时暂停读取 `/api/live`（HTTP 背压，ffmpeg 输出仍完整写入 `live.part`）并在播放推进时回收播放点 12 秒前的旧缓冲；触发 `QuotaExceededError` 时会回收旧缓冲、调低水位并等待播放推进后重试，因此 4K/HDR 等高码率档位也能持续播放到结尾（实测 4K 19 Mbps / 308 秒 / 744 MB 可起播、长播、拖动到未缓冲位置后等流追上继续播）。若需要提取长视频片段建议使用「下载」功能落盘。ffmpeg 读完全部流后会把 `<id>.live.part` 无损 remux 为 faststart MP4 缓存（`data/merge/<id>.mp4`，默认上限 2 GiB，超出按最久未使用淘汰，可用 `BILISTAGE_MERGE_CACHE_MB` 调整，目录可随时清空），再打开同稿件同清晰度直接命中缓存秒开；`.live.part` 在封装成功后保留 45 秒供尾部读取，随后自动删除（已打开的读取句柄不受影响），失败则立即删除，启动时也会清理遗留的 `*.part`。若成片是 WebView2 无法解码的编码（例如 HEVC / HDR / 杜比视界），实时流或播放器报错时会自动回退到单文件档位（`auto`，不改保存的偏好）并 toast 提示；回退后清晰度菜单仍会按本机 ffmpeg 状态把 DASH 高档位保持为可点击（不会误标「需 ffmpeg」），点击即可重试；各分辨率/编码在浏览器与 WebView2 中的解码能力取决于系统已安装的解码器与硬件。DASH 档位若上游没给音轨则不会出现在可合流列表里，仍可走单文件播放。
- **下载与 ffmpeg**：单文件 MP4 直接下载（支持 Range 续传）；DASH 分离流下载视频流与音频流后调用本机 `ffmpeg.exe` 合流为 MP4（先 `-c copy -movflags +faststart`，音频编码不兼容时回退为视频 copy + 音频 AAC 转码）。未检测到 ffmpeg 时单文件档位仍可下载，DASH 档位会在面板里提示不可用；如需合流可在 `PATH` 或项目祖先目录放置 ffmpeg，或设置 `BILISTAGE_FFMPEG=<ffmpeg.exe 路径>`。下载任务队列保存于 `data/downloads.json`，运行期数据都写在项目 / exe 同级目录，不写 C 盘临时目录。
- **真全屏**：独立网页版使用浏览器 Fullscreen API，需要用户手势触发（点按钮或按 `F`）；若浏览器拒绝（例如 iframe 未授权）会按普通 CSS 全屏降级并提示。CPUI 的真全屏由原生壳把主窗口切为无边框全屏，并把舞台 WebView2 重新对齐到整屏；按 `F11` / `Esc` 或画面右上角「退出全屏」退出。
- **PGC 内容与试看**：番剧 / 国创 / 电影 / 电视剧 / 纪录片等 PGC 稿件改走 `/pgc/player/web/playurl`；匿名访问时部分新番或会员电影只返回官方试看片段，清晰度标签会明确标注「· 试看」，完整剧集通常为 360P 单文件 MP4。若 PGC 接口只提供 DASH 而不给单文件 MP4，会退回单条 AVC 视频流（按期望清晰度选择不超过它的最高档，无声，标签带「· 无声」），不会出现画面空白。大会员专享且匿名无权的内容（上游 `-10403`）会给出明确提示。
- **内容范围**：只使用 B 站公开 Web 接口，不提供直播、登录扫码、投稿、投币、评论发送等功能；地区限制、付费或已下架的视频仍可能拿不到播放地址，此时舞台会 toast 提示并跳到下一个。
- **媒体代理容错**：`/api/media` 按「首选直链 → `backup_url` 备用 CDN（最多 4 条）→ 用 `bvid + cid + seg` 重新解析一次播放地址」的顺序尝试；视频流使用独立的媒体 HTTP 客户端（不设总超时，只限制连接 10s 与空闲读取 30s），长视频流式转发不会再被 25s 超时中途掐断。
- **全部分区的数据差异**：主分区走 `ranking/v2`（近 3 天热门榜）；番剧 / 国创 / 资讯没有排行榜，返回的是最新投稿（播放量通常较低）；二级分区在不同网络环境下可能命中近期热门流，或退回父主分区热门池按 `tname` 过滤（此时部分细分投稿较少的分区可能不足 24 条，或混入父分区内同标签的视频）。若短时间内频繁切换大量分区触发 B 站 412 风控，个别分区会显示空态提示，缓存 180 秒过期后或切换其他分区即可恢复。
- **舞台区域全黑（仅截图时）**：CPUI 是独立窗口，WebView2 是它拥有的另一个原生子窗口，`PrintWindow` 截图中间会是黑的，这是截图 API 的限制，实际显示正常（见 `shots/10-cpui-native-shell.png` 与各舞台截图）。
- **WebView2 缺失**：启动后舞台区域显示「3D 舞台启动中」，可点「在浏览器打开 3D 网页版」退化为独立网页版；安装 WebView2 Evergreen Runtime 后即可恢复。
- **搜索为空**：请确认网络能访问 `api.bilibili.com`，以及系统时间准确（WBI 签名使用本机时间）；可在设置中「重载 3D 舞台」或重启应用重试。
- **端口占用**：`--web` 默认 17860，被占用时加 `--port 0` 或换端口；桌面模式始终使用随机空闲端口，无需配置。

---

## 声明

- 本项目仅为个人学习与技术演示用途，与哔哩哔哩（bilibili）官方无关，未获官方授权或认可。
- 所有视频、封面、评论等内容与商标版权归原作者及哔哩哔哩所有；应用不存储、不分发任何视频内容，仅作为本地客户端请求公开接口并播放。
- 请勿将本项目用于商业用途或大规模抓取；因使用产生的任何问题由使用者自行承担。

## License

[MIT](LICENSE)