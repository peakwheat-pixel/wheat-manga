export type ExportFormat = 'zip' | 'pdf';
export type ExportImageFormat = 'png' | 'jpeg' | 'webp';

export interface BeginExportInput {
  book_id: string;
  export_format: ExportFormat;
  image_format: ExportImageFormat;
  output_path: string;
  upscale_enabled: boolean;
}

export interface ExportResult {
  output_path: string;
  page_count: number;
  total_bytes: number;
}
