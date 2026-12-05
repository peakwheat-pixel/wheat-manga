# New Manga v2 — SQLite v1 数据库建表与并发规范 (`DB_SCHEMA.md`)

> 适用范围：阶段 1 建表即定型，避免重演旧版 [schema.py](https://drive.google.com/file/d/1lrD0SwqMCtUxQXua6qWWQAtoa8rz15Q8/view?usp=drivesdk) 14 层历史迁移与 [connection.py](https://drive.google.com/file/d/18MOuv1wGpBU6jj0HfU7TdHnjQl2PCbzY/view?usp=drivesdk)（TASK-060）跨线程事务互锁故障。

## 1. 连接与并发红线（强制执行）
- 数据文件位置：`%APPDATA%\NewMangaV2\library.sqlite`（便携模式为程序同级 `data\library.sqlite`）。标准子目录结构：`library.sqlite`、`backups\`、`cache\clean\`（擦除底图缓存）、`models\`、`fonts\`。
- 每次打开连接必须立即执行：
  ```sql
  PRAGMA journal_mode = WAL;
  PRAGMA busy_timeout = 15000;
  PRAGMA foreign_keys = ON;
  PRAGMA synchronous = NORMAL;
  ```
- **禁止跨线程共享裸连接**：Rust 端必须使用**单写者通道（dedicated writer thread）**或**线程隔离连接池（如 `r2d2_sqlite` / `sqlx`）**，确保 UI 读操作与 7 阶段流水线逐页写盘永不互锁。
- **凭据不入库**：`app_settings` 仅保存非敏感偏好与供应商元数据（`provider_id`、`name`、`base_url`、`model`、`vlm_enabled`）；所有 LLM/云端与外部 HTTP 插件 API Key 必须走 Rust `keyring` 存入 Windows 凭据管理器，统一键名契约为 `service = "NewMangaV2"`、`account = "provider:{provider_id}"`（外部 HTTP 模型插件为 `account = "http_plugin:{model_id}"`）。

## 2. 核心表结构（SQLite v1 DDL）

```sql
-- 1. 书架（严格只读引用本地原文件，不复制原图）
CREATE TABLE IF NOT EXISTS books (
  id             TEXT PRIMARY KEY,
  title          TEXT NOT NULL,
  source_type    TEXT NOT NULL CHECK (source_type IN ('folder', 'zip', 'cbz', 'pdf', 'images')),
  source_path    TEXT NOT NULL UNIQUE,      -- folder/zip/cbz/pdf 存规范化绝对路径；images 存排序路径集合的指纹 URI `images://<sha256>`
  language_hint  TEXT NOT NULL DEFAULT 'auto' CHECK (language_hint IN ('auto', 'ja', 'ko')),
  page_count     INTEGER NOT NULL DEFAULT 0,
  cover_page_id  TEXT,
  sfx_policy     TEXT NOT NULL DEFAULT 'skip' CHECK (sfx_policy IN ('skip', 'translate')),
  created_at     TEXT NOT NULL,
  updated_at     TEXT NOT NULL
);

-- 2. 页面与逐页断点状态（支持失败页一键重跑与软删除）
CREATE TABLE IF NOT EXISTS pages (
  id                TEXT PRIMARY KEY,
  book_id           TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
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
  error_stage       TEXT,                   -- 失败所在阶段：detect|ocr|translate|inpaint|translate,inpaint
  error_message     TEXT,
  page_locked       INTEGER NOT NULL DEFAULT 0,
  is_trashed        INTEGER NOT NULL DEFAULT 0,
  clean_image_path  TEXT,                   -- 相对于数据根目录的擦除底图缓存路径（如 `cache/clean/{book_id}/{page_id}.png`）
  updated_at        TEXT NOT NULL,
  UNIQUE(book_id, page_index)
);
CREATE INDEX IF NOT EXISTS idx_pages_book_status ON pages(book_id, status);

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
```

### 2.1 并行分叉状态汇聚与失败重跑规则
- OCR 完成后，「5A 翻译 || 5B 擦除」两路并发执行，分别通过单写者通道独立更新 `pages.translate_status` 与 `pages.inpaint_status`，互不覆盖。
- 两路 Join 完成后汇总更新 `pages.status`：
  - 当 `translate_status IN ('done', 'skipped')` 且 `inpaint_status IN ('done', 'skipped')` 时，置 `status = 'done'` 并清空 `error_stage` / `error_message`。
  - 任一路为 `failed` 时置 `status = 'failed'`，`error_stage` 记录失败分支（`detect` | `ocr` | `translate` | `inpaint` | `translate,inpaint`）。
- 执行「一键重跑失败页面」时，调度器按分支状态跳过已达 `done` / `skipped` 的阶段（例如 `inpaint_status = 'done'` 且 `clean_image_path` 文件存在时，仅重跑失败的 `translate` 分支，绝不重复执行 LaMa）。

## 3. 轻量整库备份与恢复协议
- **备份**：调用 SQLite Online Backup API 生成一致性快照 `library.sqlite`，连同元数据 `manifest.json` 打包为单个 `.zip` 存入 `%APPDATA%\NewMangaV2\backups\backup-YYYYMMDD-HHMMSS.zip`（默认秒级轻量备份；设置页提供可选开关「连同 `cache/clean/` 擦除底图缓存一起打包」用于跨机完整迁移）。
- **恢复**：
  1. 解压目标 `.zip` 到临时目录，对解压出的库先执行 `PRAGMA integrity_check;`（非 `ok` 立即中止）。
  2. 将当前正在使用的 `library.sqlite` 自动备份为 `pre-restore-YYYYMMDD-HHMMSS.zip`。
  3. 获取与书籍导入落库、导出成品提交共用的提交边界锁（恢复期间二者均被阻塞），等待读写连接全部归还后原子替换数据库文件并重新打开 WAL 连接池；若备份含 `cache/clean/` 则一并切换缓存目录。库与缓存同成同败：仅在新库连接池启动成功后才删除旧缓存；新库启动失败则先从 `.rollback` 还原旧库文件，再把旧缓存换回，绝不让旧库配上新缓存。

## 4. `nm://` 受控寻址与缓存自愈协议
- **受控路由（禁止裸磁盘路径，防路径穿越）**：
  - 原图：`nm://localhost/page/{page_id}/raw`
  - 擦除底图：`nm://localhost/page/{page_id}/clean?v={updated_at}`（利用 `?v=` 版本戳刷新单框重擦后的 WebView2 图像缓存）
  - 书籍封面：`nm://localhost/book/{book_id}/cover`
  - 外置字体：`nm://localhost/font/{filename}`（受控读取 `fonts/` 下的 `.ttf/.otf` 自定义字体，严防路径穿越，工作台实时排版预览专用）
- **断链优雅自愈**：恢复轻量备份或本地缓存被清理后，若 `clean_image_path` 对应文件缺失，`nm://localhost/page/{page_id}/clean` 自动回退返回原图（绝不返回 404 白屏），并在进入工作台时提示可一键补跑擦除。
