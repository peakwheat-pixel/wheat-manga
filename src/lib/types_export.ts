export type ExportFormat = 'zip' | 'pdf';
export type ExportImageFormat = 'png' | 'jpeg' | 'webp';

export interface BeginExportInput {
  book_id: string;
  export_format: ExportFormat;
  image_format: ExportImageFormat;
  output_path: string;
  upscale_enabled: boolean;
  include_text: boolean;
}

export interface PdfTextRun {
  text: string;
  x: number;
  y: number;
  font_size: number;
  rotation: number;
  vertical: boolean;
  step_y: number;
}

export interface ExportResult {
  output_path: string;
  page_count: number;
  total_bytes: number;
}
