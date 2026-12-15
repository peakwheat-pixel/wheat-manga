# wheat-translator — SQLite v1 数据库建表与并发规范 (`DB_SCHEMA.md`)

> 适用范围：阶段 1 建表即定型，避免重演旧版 [schema.py](https://drive.google.com/file/d/1lrD0SwqMCtUxQXua6qWWQAtoa8rz15Q8/view?usp=drivesdk) 14 层历史迁移与 [connection.py](https://drive.google.com/file/d/18MOuv1wGpBU6jj0HfU7TdHnjQl2PCbzY/view?usp=drivesdk)（TASK-060）跨线程事务互锁故障。

## 1. 连接与并发红线（强制执行）
- 数据文件位置：`%APPDATA%\wheat-translator\library.sqlite`（升级时若 `%APPDATA%\NewMangaV2\library.sqlite` 已存在则自动沿用；便携模式为程序同级 `data\library.sqlite`）。标准子目录结构：`library.sqlite`、`backups\`、`cache\clean\`（擦除底图缓存）、`cache\thumb\`（页面缩略图缓存）、`export-staging\`（导出暂存，成品提交后才出现在目标位置）、`models\`、`fonts\`、`logs\`（运行日志）。同一数据根只允许一个实例运行（`.instance.lock`）；`.restore-recovery\` 是恢复进行中的现场标记，存在时拒绝启动。
- 每次打开连接必须立即执行：
  ```sql
  PRAGMA busy_timeout = 15000;
  PRAGMA journal_mode = WAL;
  PRAGMA foreign_keys = ON;
  PRAGMA synchronous = NORMAL;
  ```
  `busy_timeout` 必须排在 `journal_mode` 之前：新连接确认 WAL 模式要先取数据库文件的共享锁并打开 wal-index，没有超时保护时一旦撞上写连接的检查点窗口会立刻报 `database is locked`。
- **禁止跨线程共享裸连接**：Rust 端必须使用**单写者通道（dedicated writer thread）**或**线程隔离连接池（如 `r2d2_sqlite` / `sqlx`）**，确保 UI 读操作与 7 阶段流水线逐页写盘永不互锁。
- **凭据不入库**：`app_settings` 仅保存非敏感偏好与供应商元数据（`provider_id`、`name`、`base_url`、`model`、`vlm_enabled`）；所有 LLM/云端与外部 HTTP 插件 API Key 必须走 Rust `keyring` 存入 Windows 凭据管理器，统一键名契约为 `service = "wheat-translator"`（兼容读取旧版 `"NewMangaV2"`）、`account = "provider:{provider_id}"`（外部 HTTP 模型插件为 `account = "http_plugin:{task}:{model_id}"`；删除时连同早期的 `http_plugin:{model_id}` 一并清理）。

## 2. 核心表结构（SQLite v1 DDL）

下面的 DDL 与 `src-tauri/src/db/schema.rs` 的 `SCHEMA_SQL` 逐列一致。早于章节 / 标签功能的旧库，由同目录的 `schema_migrate.rs` 在启动时幂等补齐 `books` 的两个新增列、`pages.chapter_id` 与 `chapters` / `tags` / `book_tags` 三张表。

```sql
-- 1. 书架（严格只读引用本地原文件，不复制原图）
CREATE TABLE IF NOT EXISTS books (
  id             TEXT PRIMARY KEY,
  title          TEXT NOT NULL,
  source_type    TEXT NOT NULL CHECK (source_type IN ('folder', 'zip', 'cbz', 'pdf', 'images', 'collection', 'quick')),
  source_path    TEXT NOT NULL UNIQUE,      -- folder/zip/cbz/pdf 存规范化绝对路径；images 存排序路径集合的指纹 URI `images://<sha256>`；collection（带章节的书）存 `collection://<book_id>`；quick（快速翻译工作区）存 `quick://<book_id>`
  language_hint  TEXT NOT NULL DEFAULT 'auto' CHECK (language_hint IN ('auto', 'ja', 'ko')),
  page_count     INTEGER NOT NULL DEFAULT 0,
  cover_page_id  TEXT,
  sfx_policy     TEXT NOT NULL DEFAULT 'skip' CHECK (sfx_policy IN ('skip', 'translate')),
  description    TEXT NOT NULL DEFAULT '',
  is_quick_workspace INTEGER NOT NULL DEFAULT 0, -- 快速翻译工作区标记；工作区转存为书之后取消
  created_at     TEXT NOT NULL,
  updated_at     TEXT NOT NULL
);

-- 2. 页面与逐页断点状态（支持失败页一键重跑与软删除）
CREATE TABLE IF NOT EXISTS pages (
  id                TEXT PRIMARY KEY,
  book_id           TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
  chapter_id        TEXT REFERENCES chapters(id) ON DELETE CASCADE, -- 所属章节；在书架删除章节时连同页面一并删除
  page_index        INTEGER NOT NULL,
  rel_path          TEXT NOT NULL,          -- folder: 相对路径; zip/cbz: 条目名; pdf: `page:{index}`; images: 单图规范化绝对路径（仅受控 page_id 读取）
  width             INTEGER NOT NULL DEFAULT 0,
  height            INTEGER NOT NULL DEFAULT 0,
  is_webtoon_strip  INTEGER NOT NULL DEFAULT 0, -- h/w > 4.0 自动标记
  status            TEXT NOT NULL DEFAULT 'pending'
                    CHECK (status IN ('pending', 'detected', 'ocr_done', 'translated', 'inpainted', 'done', 'failed')),
  translate_status  TEXT NOT NULL DEFAULT 'pending'
                    CHECK (translate_status IN ('pending', 'done', 'skipped', 'failed')),
  inpaint_status    TEXT NOT NULL DEFAULT 'pending'
                    CHECK (inpaint_status IN ('pending', 'done', 'skipped', 'failed')),
  error_stage       TEXT,                   -- 失败所在阶段：detect|ocr|translate|inpaint|translate,inpaint；启动时把上次运行中途停下的页面标为失败，此前没有记录阶段的写作 interrupted
  error_message     TEXT,
  page_locked       INTEGER NOT NULL DEFAULT 0,
  is_trashed        INTEGER NOT NULL DEFAULT 0,
  clean_image_path  TEXT,                   -- 相对于数据根目录的擦除底图缓存路径（如 `cache/clean/{book_id}/{page_id}.png`）
  updated_at        TEXT NOT NULL,
  UNIQUE(book_id, page_index)
);
CREATE INDEX IF NOT EXISTS idx_pages_book_status ON pages(book_id, status);
CREATE INDEX IF NOT EXISTS idx_pages_chapter ON pages(chapter_id, page_index);

-- 3. 文本区域（归一化 0..1 坐标 + 译文/擦除双独立锁 + 自动配色）
CREATE TABLE IF NOT EXISTS regions (
  id                  TEXT PRIMARY KEY,
  page_id             TEXT NOT NULL REFERENCES pages(id) ON DELETE CASCADE,
  sort_order          INTEGER NOT NULL DEFAULT 0,
  panel_index         INTEGER,              -- 分镜框序号，用于阅读顺序排序
  bbox_x              REAL NOT NULL,
  bbox_y              REAL NOT NULL,
  bbox_w              REAL NOT NULL,
  bbox_h              REAL NOT NULL,
  polygon_json        TEXT,                 -- 归一化 0..1 多边形顶点数组 JSON `[[x,y], ...]`；无分割掩膜时为 NULL（由 bbox 膨胀生成）
  in_bubble           INTEGER NOT NULL DEFAULT 1, -- 统一路由标志
  is_sfx              INTEGER NOT NULL DEFAULT 0, -- 拟声词标志
  source_text         TEXT NOT NULL DEFAULT '',
  translated_text     TEXT NOT NULL DEFAULT '',
  font_family         TEXT,
  font_size           REAL,
  writing_mode        TEXT NOT NULL DEFAULT 'vertical' CHECK (writing_mode IN ('vertical', 'horizontal')),
  text_color          TEXT NOT NULL DEFAULT '#000000',
  stroke_color        TEXT,
  bg_color            TEXT,
  stroke_width        REAL NOT NULL DEFAULT 0.0,    -- 描边粗细（px，0 表示无描边）
  rotation            REAL NOT NULL DEFAULT 0.0,    -- 旋转角度（deg，韩漫斜向文字）
  line_height         REAL NOT NULL DEFAULT 1.25,   -- 行高倍率
  letter_spacing      REAL NOT NULL DEFAULT 0.0,    -- 字距（em）
  text_align          TEXT NOT NULL DEFAULT 'center' CHECK (text_align IN ('start', 'center', 'end')),
  style_json          TEXT NOT NULL DEFAULT '{}',   -- 扩展排版属性兜底 JSON
  inpaint_mode        TEXT NOT NULL DEFAULT 'lama' CHECK (inpaint_mode IN ('lama', 'auto', 'solid_fill', 'custom')),
  translation_locked  INTEGER NOT NULL DEFAULT 0, -- 译文锁：重译/失败重跑跳过
  inpaint_locked      INTEGER NOT NULL DEFAULT 0, -- 擦除锁：重擦跳过
  region_locked       INTEGER NOT NULL DEFAULT 0, -- 框位锁：重新检测跳过
  manual_edited       INTEGER NOT NULL DEFAULT 0,
  updated_at          TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_regions_page_order ON regions(page_id, sort_order);

-- 4. 书籍级与全局术语表 / 禁翻表
CREATE TABLE IF NOT EXISTS glossary_terms (
  id                 TEXT PRIMARY KEY,
  book_id            TEXT REFERENCES books(id) ON DELETE CASCADE, -- NULL 表示全局生效
  source_term        TEXT NOT NULL,
  target_term        TEXT NOT NULL DEFAULT '',
  is_do_not_translate INTEGER NOT NULL DEFAULT 0,
  note               TEXT,
  updated_at         TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_glossary_book ON glossary_terms(book_id);

-- 5. 翻译 Prompt 模板（内置 3 套 + 用户自定义）
CREATE TABLE IF NOT EXISTS prompt_templates (
  id            TEXT PRIMARY KEY,
  name          TEXT NOT NULL UNIQUE,
  category      TEXT NOT NULL CHECK (category IN ('ja_casual', 'ko_webtoon', 'literal', 'custom')),
  system_prompt TEXT NOT NULL,
  user_prompt   TEXT NOT NULL,
  is_builtin    INTEGER NOT NULL DEFAULT 0,
  updated_at    TEXT NOT NULL
);

-- 6. 精修问题打点（阅读器/工作台均可钉点，精修按列表消项）
CREATE TABLE IF NOT EXISTS issue_markers (
  id          TEXT PRIMARY KEY,
  book_id     TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
  page_id     TEXT NOT NULL REFERENCES pages(id) ON DELETE CASCADE,
  region_id   TEXT REFERENCES regions(id) ON DELETE SET NULL,
  pos_x       REAL,                         -- 归一化坐标 0..1；NULL 表示整页标记
  pos_y       REAL,
  kind        TEXT NOT NULL DEFAULT 'translation' CHECK (kind IN ('translation', 'inpaint', 'typeset', 'ocr', 'other')),
  note        TEXT NOT NULL DEFAULT '',
  state       TEXT NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'resolved')),
  created_at  TEXT NOT NULL,
  resolved_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_issues_book_state ON issue_markers(book_id, state);

-- 7. 按书记忆阅读状态与书签
CREATE TABLE IF NOT EXISTS reading_state (
  book_id            TEXT PRIMARY KEY REFERENCES books(id) ON DELETE CASCADE,
  current_page_index INTEGER NOT NULL DEFAULT 0,
  scroll_offset_y    REAL NOT NULL DEFAULT 0,
  read_direction     TEXT NOT NULL DEFAULT 'rtl' CHECK (read_direction IN ('rtl', 'ltr', 'webtoon')),
  layout_mode        TEXT NOT NULL DEFAULT 'single' CHECK (layout_mode IN ('single', 'double', 'strip')),
  bookmarks_json     TEXT NOT NULL DEFAULT '[]',
  updated_at         TEXT NOT NULL
);

-- 8. 非敏感应用设置（绝不存 API Key）
CREATE TABLE IF NOT EXISTS app_settings (
  key        TEXT PRIMARY KEY,
  value_json TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

-- 9. 章节、标签与书籍-标签关联
CREATE TABLE IF NOT EXISTS chapters (
  id          TEXT PRIMARY KEY,
  book_id     TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
  title       TEXT NOT NULL,
  sort_order  INTEGER NOT NULL DEFAULT 0,
  source_type TEXT NOT NULL CHECK (source_type IN ('folder', 'zip', 'cbz', 'pdf', 'images')),
  source_path TEXT NOT NULL,
  page_count  INTEGER NOT NULL DEFAULT 0,
  created_at  TEXT NOT NULL,
  updated_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_chapters_book_order ON chapters(book_id, sort_order);

CREATE TABLE IF NOT EXISTS tags (
  id         TEXT PRIMARY KEY,
  name       TEXT NOT NULL UNIQUE,
  color      TEXT NOT NULL DEFAULT '#64748b',
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS book_tags (
  book_id TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
  tag_id  TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  PRIMARY KEY(book_id, tag_id)
);
CREATE INDEX IF NOT EXISTS idx_book_tags_tag ON book_tags(tag_id);
```

### 2.1 并行分叉状态汇聚与失败重跑规则
- OCR 完成后，「5A 翻译 || 5B 擦除」两路并发执行，分别通过单写者通道独立更新 `pages.translate_status` 与 `pages.inpaint_status`，互不覆盖。
- 两路 Join 完成后汇总更新 `pages.status`：
  - 当 `translate_status IN ('done', 'skipped')` 且 `inpaint_status IN ('done', 'skipped')` 时，置 `status = 'done'` 并清空 `error_stage` / `error_message`。
  - 任一路为 `failed` 时置 `status = 'failed'`，`error_stage` 记录失败分支（`detect` | `ocr` | `translate` | `inpaint` | `translate,inpaint`）。
- 执行「一键重跑失败页面」时，调度器按分支状态跳过已达 `done` / `skipped` 的阶段（例如 `inpaint_status = 'done'` 且 `clean_image_path` 文件存在时，仅重跑失败的 `translate` 分支，绝不重复执行 LaMa）。
- **待处理标志存于 `regions.style_json`**：发起 OCR / 翻译 / 擦除前先写入 `ocr_failed`、`translation_pending`、`inpaint_pending`，成功后才清除。重跑失败页时只补跑带标志的框：不重新检测，不覆盖已成功的译文与底图；人工修改原文或译文会清除对应标志。
- **译文写回与页面状态同一事务**：流水线把一页译文写入 `regions.translated_text` 并清除 `translation_pending`，与 `pages.translate_status` / `pages.status` 的落盘在同一个事务内提交，不会留下「译文已写入、页面仍为 pending」的半完成状态。
- **局部 OCR 失败**：OCR 返回空白文本的框按失败处理，保留原像素并写入 `ocr_failed`，整页置 `status = 'failed'`、`error_stage = 'ocr'`；同页识别成功的框照常翻译与擦除。
- **擦除锁的保护范围**：`inpaint_locked = 1` 的框恒按其保存的矩形外扩 5px 保护，不使用多边形或新检测到的分割掩膜；新检测到的掩膜只套用到位置完全一致且唯一、未被人工编辑或锁定的框。

## 3. 轻量整库备份与恢复协议
- **备份**：整次备份持有来源提交锁（与导入落库、删书、删除备份互斥），在同一屏障内用 SQLite Online Backup API 生成 `library.sqlite` 快照并复制缓存，不会取到「库旧、缓存新」的跨代组合。成品为 `backups\backup-YYYYMMDD-HHMMSS.zip`，清单 `manifest.json` 声明 `schema_version` 与 `includes_clean_cache`；设置页可选连同 `cache\clean\` 擦除底图一起打包。
- **备份包白名单**（打包与恢复校验共用同一规则，只能少收不能多收）：只接受 `library.sqlite`（≤ 4GB）、`manifest.json`（≤ 64KB）与 `cache/clean/` 下不超过四段路径的 `.png`（单个 ≤ 512MB）；条目数 ≤ 100000、解压总量 ≤ 32GB；路径不得含 `..`、盘符、备用数据流或保留设备名，并按大小写不敏感拒绝重复条目。缓存目录里的 `desktop.ini`、`Thumbs.db`、临时文件与链接不打包。备份生成后立即按同一白名单自检。
- **恢复**：
  1. 解压到 `backups\.restore-stage-*`，按上述白名单校验。
  2. 校验解压出的库：`PRAGMA integrity_check`、外键一致性、结构与可信 schema 逐项一致（`trusted_schema = OFF`，拒绝附加的触发器与视图）、书籍与页面 ID 只含字母数字与 `-` / `_`、`clean_image_path` 必须等于规范路径、封面与问题打点不得跨书跨页。
  3. 来源确认：对备份相对当前书架**新增**的来源路径求 SHA-256 摘要；恢复请求必须带回该摘要（拒绝时的错误文本以 `NM_TRUST_SOURCES:` 开头），未确认前不访问任何文件系统路径。
  4. 换入前生成 `pre-restore-YYYYMMDD-HHMMSS.zip` 留底（固定包含缓存），用于撤销整次恢复。
  5. 整代交换：先把当前库文件与整个 `cache\clean\` 移入 `.restore-recovery\`，再装入新库与随包缓存。不含缓存的备份换入空目录，避免误用本机同 ID 的另一代底图。新库以「不自动建库」的方式重新打开成功后，才移走恢复标记。
  6. 任一步失败：先移走新代文件，再按相反顺序放回旧代；旧库无法重新打开时停用写入并保留 `.restore-recovery\` 现场。启动时发现 `.restore-recovery\` 或 `*.rollback` 即拒绝启动，不会创建空库。
- **原件保护**：`cache\`、`backups\`、`export-staging\`、`.restore-recovery\` 下的文件不能作为漫画原件导入；写缓存与删缓存前核对全库来源路径，「没有任何来源落在缓存目录里」这一结论只在导入、删书、整库恢复之后重算一次，其余时候直接复用。

## 4. `nm://` 受控寻址与缓存自愈协议
- **受控路由（禁止裸磁盘路径，防路径穿越）**：
  - 原图：`nm://localhost/page/{page_id}/raw`
  - 擦除底图：`nm://localhost/page/{page_id}/clean?v={updated_at}`（利用 `?v=` 版本戳刷新单框重擦后的 WebView2 图像缓存）
  - 严格底图：`nm://localhost/page/{page_id}/clean?require_clean=1`（同一路由附带该参数时不回退原图，底图缺失返回 HTTP 409 且不缓存；导出成品时用它避免把带原文的图当成擦除底图）
  - 页面缩略图：`nm://localhost/page/{page_id}/thumb`（读取或懒生成页面 JPEG 缩略图，长边不超过 280px，缓存在 `cache\thumb\{book_id}\{page_id}.jpg`；`Cache-Control: public, max-age=3600`）
  - 书籍封面：`nm://localhost/book/{book_id}/cover`
  - 外置字体：`nm://localhost/font/{filename}`（受控读取 `fonts/` 下的 `.ttf/.otf` 自定义字体，严防路径穿越，工作台实时排版预览专用）
- **断链优雅自愈**：恢复轻量备份或本地缓存被清理后，若 `clean_image_path` 对应文件缺失，`nm://localhost/page/{page_id}/clean` 自动回退返回原图（绝不返回 404 白屏），并在进入工作台时提示可一键补跑擦除。
