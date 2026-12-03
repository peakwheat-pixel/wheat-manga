export type NavTab = 'bookshelf' | 'workbench' | 'reader' | 'settings';

export type LanguageHint = 'auto' | 'ja' | 'ko';
export type SfxPolicy = 'skip' | 'translate';
export type SourceType = 'folder' | 'zip' | 'cbz' | 'pdf' | 'images';

export interface BookSummary {
  id: string;
  title: string;
  source_type: SourceType;
  source_path: string;
  language_hint: LanguageHint;
  page_count: number;
  cover_page_id: string | null;
  sfx_policy: SfxPolicy;
  done_count: number;
  failed_count: number;
  created_at: string;
  updated_at: string;
}

export interface PageItem {
  id: string;
  book_id: string;
  page_index: number;
  rel_path: string;
  width: number;
  height: number;
  is_webtoon_strip: boolean;
  status: string;
  translate_status: string;
  inpaint_status: string;
  error_stage: string | null;
  error_message: string | null;
  page_locked: boolean;
  is_trashed: boolean;
  clean_image_path: string | null;
  updated_at: string;
}

export interface ReadingStateItem {
  book_id: string;
  current_page_index: number;
  scroll_offset_y: number;
  read_direction: 'rtl' | 'ltr' | 'webtoon';
  layout_mode: 'single' | 'double' | 'strip';
  bookmarks_json: string;
  updated_at: string;
}

export interface PromptTemplateItem {
  id: string;
  name: string;
  category: string;
  system_prompt: string;
  user_prompt: string;
  is_builtin: boolean;
  updated_at: string;
}

export interface ProviderConfig {
  provider_id: string;
  name: string;
  base_url: string;
  model: string;
  vlm_enabled: boolean;
  has_secret: boolean;
}

export interface SaveProviderInput {
  provider_id: string;
  name: string;
  base_url: string;
  model: string;
  vlm_enabled: boolean;
  api_key?: string | null;
}

export interface ModelPluginInfo {
  id: string;
  name: string;
  task: string;
  backend: string;
  arch: string;
  languages: string[];
  dir_path: string;
  weights_ready: boolean;
  sha256_verified: boolean | null;
  total_bytes: number;
  error: string | null;
}

export interface BackupEntry {
  filename: string;
  size_bytes: number;
  created_at: string;
}

export interface AppInfo {
  version: string;
  data_root: string;
  is_portable: boolean;
  models_dir: string;
  fonts_dir: string;
  backups_dir: string;
  cuda_enabled: boolean;
}

export interface FontItem {
  name: string;
  filename: string;
  path: string;
  format: string;
  source: 'custom' | 'system';
}
