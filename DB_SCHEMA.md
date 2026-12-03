# New Manga v2 — SQLite v1 数据库建表与并发规范 (`DB_SCHEMA.md`)

> 适用范围：阶段 1 建表即定型，避免重演旧版 [schema.py](https://drive.google.com/file/d/1lrD0SwqMCtUxQXua6qWWQAtoa8rz15Q8/view?usp=drivesdk) 14 层历史迁移与 [connection.py](https://drive.google.com/file/d/18MOuv1wGpBU6jj0HfU7TdHnjQl2PCbzY/view?usp=drivesdk)（TASK-060）跨线程事务互锁故障。

## 1. 连接与并发红线（强制执行）
- 数据文件位置：`%APPDATA%\NewMangaV2\library.sqlite`（便携模式为程序同级 `data\library.sqlite`）。
- 每次打开连接必须立即执行：
  ```sql
  PRAGMA journal_mode = WAL;
  PRAGMA busy_timeout = 15000;
  PRAGMA foreign_keys = ON;
  PRAGMA synchronous = NORMAL;
  ```
- **禁止跨线程共享裸连接**：Rust 端必须使用**单写者通道（dedicated writer thread）**或**线程隔离连接池（如 `r2d2_sqlite` / `sqlx`）**，确保 UI 读操作与 7 阶段流水线逐页写盘永不互锁。
- **凭据不入库**：`app_settings` 仅保存非敏感偏好；所有 LLM/云端 API Key 必须走 Rust `keyring` 存入 Windows 凭据管理器。

## 2. 核心表结构（SQLite v1 DDL）

```sql
-- 1. 书架（严格只读引用本地原文件，不复制原图）
CREATE TABLE IF NOT EXISTS books (
  id             TEXT PRIMARY KEY,
  title          TEXT NOT NULL,
  source_type    TEXT NOT NULL CHECK (source_type IN ('folder', 'zip', 'cbz', 'pdf', 'images')),
  source_path    TEXT NOT NULL UNIQUE,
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
  rel_path          TEXT NOT NULL,          -- 相对路径或压缩包内条目名
  width             INTEGER NOT NULL DEFAULT 0,
  height            INTEGER NOT NULL DEFAULT 0,
  is_webtoon_strip  INTEGER NOT NULL DEFAULT 0, -- h/w > 4.0 自动标记
  status            TEXT NOT NULL DEFAULT 'pending'
                    CHECK (status IN ('pending', 'detected', 'ocr_done', 'translated', 'inpainted', 'done', 'failed')),
  error_stage       TEXT,                   -- 失败所在阶段：detect|ocr|translate|inpaint
  error_message     TEXT,
  page_locked       INTEGER NOT NULL DEFAULT 0,
  is_trashed        INTEGER NOT NULL DEFAULT 0,
  clean_image_path  TEXT,                   -- 擦除后底图缓存相对路径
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
  polygon_json        TEXT,                 -- 可选多边形顶点 JSON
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

## 3. 轻量整库备份与恢复协议
- **备份**：调用 SQLite Online Backup API 生成一致性快照 `library.sqlite`，连同元数据打包为单个 `.zip` 存入 `%APPDATA%\NewMangaV2\backups\backup-YYYYMMDD-HHMMSS.zip`。
- **恢复**：
  1. 解压目标 `.zip` 到临时目录，对解压出的库先执行 `PRAGMA integrity_check;`（非 `ok` 立即中止）。
  2. 将当前正在使用的 `library.sqlite` 自动备份为 `pre-restore-YYYYMMDD-HHMMSS.zip`。
  3. 暂停写队列、原子替换数据库文件并重新打开 WAL 连接池。
