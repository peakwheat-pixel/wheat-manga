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

CREATE TABLE IF NOT EXISTS pages (
  id                TEXT PRIMARY KEY,
  book_id           TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
  page_index        INTEGER NOT NULL,
  rel_path          TEXT NOT NULL,
  width             INTEGER NOT NULL DEFAULT 0,
  height            INTEGER NOT NULL DEFAULT 0,
  is_webtoon_strip  INTEGER NOT NULL DEFAULT 0,
  status            TEXT NOT NULL DEFAULT 'pending'
                    CHECK (status IN ('pending', 'detected', 'ocr_done', 'translated', 'inpainted', 'done', 'failed')),
  translate_status  TEXT NOT NULL DEFAULT 'pending'
                    CHECK (translate_status IN ('pending', 'done', 'skipped', 'failed')),
  inpaint_status    TEXT NOT NULL DEFAULT 'pending'
                    CHECK (inpaint_status IN ('pending', 'done', 'skipped', 'failed')),
  error_stage       TEXT,
  error_message     TEXT,
  page_locked       INTEGER NOT NULL DEFAULT 0,
  is_trashed        INTEGER NOT NULL DEFAULT 0,
  clean_image_path  TEXT,
  updated_at        TEXT NOT NULL,
  UNIQUE(book_id, page_index)
);
CREATE INDEX IF NOT EXISTS idx_pages_book_status ON pages(book_id, status);

CREATE TABLE IF NOT EXISTS regions (
  id                  TEXT PRIMARY KEY,
  page_id             TEXT NOT NULL REFERENCES pages(id) ON DELETE CASCADE,
  sort_order          INTEGER NOT NULL DEFAULT 0,
  panel_index         INTEGER,
  bbox_x              REAL NOT NULL,
  bbox_y              REAL NOT NULL,
  bbox_w              REAL NOT NULL,
  bbox_h              REAL NOT NULL,
  polygon_json        TEXT,
  in_bubble           INTEGER NOT NULL DEFAULT 1,
  is_sfx              INTEGER NOT NULL DEFAULT 0,
  source_text         TEXT NOT NULL DEFAULT '',
  translated_text     TEXT NOT NULL DEFAULT '',
  font_family         TEXT,
  font_size           REAL,
  writing_mode        TEXT NOT NULL DEFAULT 'vertical' CHECK (writing_mode IN ('vertical', 'horizontal')),
  text_color          TEXT NOT NULL DEFAULT '#000000',
  stroke_color        TEXT,
  bg_color            TEXT,
  stroke_width        REAL NOT NULL DEFAULT 0.0,
  rotation            REAL NOT NULL DEFAULT 0.0,
  line_height         REAL NOT NULL DEFAULT 1.25,
  letter_spacing      REAL NOT NULL DEFAULT 0.0,
  text_align          TEXT NOT NULL DEFAULT 'center' CHECK (text_align IN ('start', 'center', 'end')),
  style_json          TEXT NOT NULL DEFAULT '{}',
  inpaint_mode        TEXT NOT NULL DEFAULT 'lama' CHECK (inpaint_mode IN ('lama', 'auto', 'solid_fill', 'custom')),
  translation_locked  INTEGER NOT NULL DEFAULT 0,
  inpaint_locked      INTEGER NOT NULL DEFAULT 0,
  region_locked       INTEGER NOT NULL DEFAULT 0,
  manual_edited       INTEGER NOT NULL DEFAULT 0,
  updated_at          TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_regions_page_order ON regions(page_id, sort_order);

CREATE TABLE IF NOT EXISTS glossary_terms (
  id                  TEXT PRIMARY KEY,
  book_id             TEXT REFERENCES books(id) ON DELETE CASCADE,
  source_term         TEXT NOT NULL,
  target_term         TEXT NOT NULL DEFAULT '',
  is_do_not_translate INTEGER NOT NULL DEFAULT 0,
  note                TEXT,
  updated_at          TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_glossary_book ON glossary_terms(book_id);

CREATE TABLE IF NOT EXISTS prompt_templates (
  id            TEXT PRIMARY KEY,
  name          TEXT NOT NULL UNIQUE,
  category      TEXT NOT NULL CHECK (category IN ('ja_casual', 'ko_webtoon', 'literal', 'custom')),
  system_prompt TEXT NOT NULL,
  user_prompt   TEXT NOT NULL,
  is_builtin    INTEGER NOT NULL DEFAULT 0,
  updated_at    TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS issue_markers (
  id          TEXT PRIMARY KEY,
  book_id     TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
  page_id     TEXT NOT NULL REFERENCES pages(id) ON DELETE CASCADE,
  region_id   TEXT REFERENCES regions(id) ON DELETE SET NULL,
  pos_x       REAL,
  pos_y       REAL,
  kind        TEXT NOT NULL DEFAULT 'translation' CHECK (kind IN ('translation', 'inpaint', 'typeset', 'ocr', 'other')),
  note        TEXT NOT NULL DEFAULT '',
  state       TEXT NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'resolved')),
  created_at  TEXT NOT NULL,
  resolved_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_issues_book_state ON issue_markers(book_id, state);

CREATE TABLE IF NOT EXISTS reading_state (
  book_id            TEXT PRIMARY KEY REFERENCES books(id) ON DELETE CASCADE,
  current_page_index INTEGER NOT NULL DEFAULT 0,
  scroll_offset_y    REAL NOT NULL DEFAULT 0,
  read_direction     TEXT NOT NULL DEFAULT 'rtl' CHECK (read_direction IN ('rtl', 'ltr', 'webtoon')),
  layout_mode        TEXT NOT NULL DEFAULT 'single' CHECK (layout_mode IN ('single', 'double', 'strip')),
  bookmarks_json     TEXT NOT NULL DEFAULT '[]',
  updated_at         TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS app_settings (
  key        TEXT PRIMARY KEY,
  value_json TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
