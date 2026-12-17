export type ExportFormat =
  | 'zip'
  | 'zip_flat'
  | 'chapter_zips'
  | 'cbz'
  | 'cbz_flat'
  | 'chapter_cbzs'
  | 'pdf'
  | 'images'
  | 'images_flat';
export type ExportImageFormat = 'png' | 'jpeg' | 'webp' | 'webp_lossless' | 'jxl' | 'jxl_lossless';
export type ExportPixelFormat = 'encoded' | 'rgba8';

export interface BeginExportInput {
  book_id: string;
  export_format: ExportFormat;
  image_format: ExportImageFormat;
  upscale_enabled: boolean;
  include_text: boolean;
}

export interface PdfTextRun {
  text: string;
  /** 行 / 列首个字符的锚点，归一化到源位图尺寸 */
  x: number;
  y: number;
  /** 源位图像素 */
  font_size: number;
  rotation: number;
  vertical: boolean;
  step_y: number;
  /** 与 text 各字符一一对应的步进（源位图像素，含字间距） */
  advances: number[];
}

export interface ExportResult {
  page_count: number;
  total_bytes: number;
}
