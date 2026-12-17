export type NavTab = 'bookshelf' | 'workbench' | 'reader' | 'settings';

export type LanguageHint = 'auto' | 'ja' | 'ko' | 'en';
export type SfxPolicy = 'skip' | 'translate';
export type SourceType = 'folder' | 'zip' | 'cbz' | 'pdf' | 'images' | 'collection' | 'quick';
export type PipelineMode = 'full' | 'staggered' | 'detect' | 'ocr_translate' | 'translate' | 'inpaint' | 'retypeset';

export interface BrushStrokePoint {
  x: number;
  y: number;
}

export interface TagItem {
  id: string;
  name: string;
  color: string;
  created_at: string;
}

export interface ChapterSummary {
  id: string;
  book_id: string;
  title: string;
  subtitle?: string | null;
  sort_order: number;
  source_type: Exclude<SourceType, 'collection' | 'quick'>;
  source_path: string;
  page_count: number;
  done_count: number;
  failed_count: number;
  awaiting_translation?: number;
  first_page_index: number | null;
  created_at: string;
  updated_at: string;
}

export interface BookSummary {
  id: string;
  title: string;
  chinese_title?: string;
  source_type: SourceType;
  source_path: string;
  language_hint: LanguageHint;
  page_count: number;
  cover_page_id: string | null;
  sfx_policy: SfxPolicy;
  description: string;
  is_quick_workspace: boolean;
  chapter_count: number;
  tags: TagItem[];
  done_count: number;
  failed_count: number;
  created_at: string;
  updated_at: string;
}

export interface PageItem {
  id: string;
  book_id: string;
  chapter_id: string | null;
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
  clean_file_missing?: boolean;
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
  mode?: import('./translation').TranslationMode;
  capability?: import('./translation').Capability;
  local?: boolean;
  legacy_images?: boolean;
  provider_id: string;
  name: string;
  base_url: string;
  model: string;
  vlm_enabled: boolean;
  disable_thinking: boolean;
  has_secret: boolean;
  /** 本机服务未监听时执行的启动命令；只有回环地址会执行 */
  launch_command?: string | null;
}

export interface SaveProviderInput {
  provider_id: string;
  name: string;
  base_url: string;
  model: string;
  vlm_enabled: boolean;
  disable_thinking: boolean;
  api_key?: string | null;
  /** 本机服务未监听时执行的启动命令；留空表示不自动拉起 */
  launch_command?: string | null;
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
  authorized?: boolean;
  has_secret?: boolean | null;
  defaults?: Record<string, unknown> | null;
  error: string | null;
}

export interface BackupEntry {
  filename: string;
  size_bytes: number;
  created_at: string;
}

export interface RestoreBackupResult {
  db_restored: boolean;
  cache_restored: boolean;
  warning: string | null;
}

export interface AppInfo {
  version: string;
  data_root: string;
  is_portable: boolean;
  models_dir: string;
  fonts_dir: string;
  backups_dir: string;
  logs_dir: string;
  cuda_enabled: boolean;
  cuda_runtime_ready: boolean;
  cuda_status_message: string;
  vram_budget_note: string;
  /** V65 验收开关：数据目录存在 `nm-v65-throw-workbench.flag` 时为 true */
  debug_throw_workbench?: boolean;
}

export interface FontItem {
  name: string;
  /** 列表显示名（族名加子族名，同一族名的多个字重靠它区分）；旧版本后端没有这个字段 */
  display_name?: string;
  filename: string;
  path: string;
  format: string;
  source: 'custom' | 'system';
}

export interface RegionItem {
  id: string;
  page_id: string;
  sort_order: number;
  panel_index: number | null;
  bbox_x: number;
  bbox_y: number;
  bbox_w: number;
  bbox_h: number;
  polygon_json: string | null;
  in_bubble: boolean;
  is_sfx: boolean;
  source_text: string;
  translated_text: string;
  font_family: string | null;
  font_size: number | null;
  writing_mode: 'vertical' | 'horizontal';
  text_color: string;
  stroke_color: string | null;
  bg_color: string | null;
  stroke_width: number;
  rotation: number;
  line_height: number;
  letter_spacing: number;
  text_align: string;
  style_json: string;
  inpaint_mode: string;
  translation_locked: boolean;
  inpaint_locked: boolean;
  region_locked: boolean;
  manual_edited: boolean;
  updated_at: string;
}

export interface GlossaryTermItem {
  id: string;
  book_id: string | null;
  source_term: string;
  target_term: string;
  is_do_not_translate: boolean;
  note: string | null;
  updated_at: string;
}

export interface SaveGlossaryInput {
  id: string | null;
  book_id: string | null;
  source_term: string;
  target_term: string;
  is_do_not_translate: boolean;
  note: string | null;
}

export interface SavePromptTemplateInput {
  id: string | null;
  name: string;
  category: 'ja_casual' | 'ko_webtoon' | 'literal' | 'custom';
  system_prompt: string;
  user_prompt: string;
}

export interface PipelineProgressEvent {
  book_id: string;
  page_id: string | null;
  page_index: number;
  total_pages: number;
  stage: string;
  message: string;
  step_key?: string | null;
  step_status?: string | null;
  step_elapsed_ms?: number | null;
  mode?: string | null;
}

export interface PipelineRunSummary {
  translation?: { mode: string | null; requests: number; reviewed: number; review_pending: number; batches: number; locked: number };
  book_id: string;
  total_pages: number;
  succeeded: number;
  failed: number;
  skipped: number;
  canceled: boolean;
  halt_reason?: string | null;
}

export interface VramResidencyStatus {
  visual_loaded: boolean;
  active_visual_slot: string | null;
  local_llm_origins: string[];
  idle_release_secs: number;
  remaining_secs: number | null;
}

export interface ApplyTypesetScopeInput {
  book_id: string;
  page_id: string | null;
  override_manual?: boolean;
}

export * from './types_workbench';
export * from './types_export';
