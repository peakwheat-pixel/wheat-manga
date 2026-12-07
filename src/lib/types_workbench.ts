export type WorkbenchToolMode = 'select' | 'draw' | 'issue' | 'restore_brush' | 'inpaint_brush';
export type IssueKind = 'translation' | 'inpaint' | 'typeset' | 'ocr' | 'other';
export type IssueState = 'open' | 'resolved';

export interface CreateRegionInput {
  page_id: string;
  bbox_x: number;
  bbox_y: number;
  bbox_w: number;
  bbox_h: number;
  in_bubble: boolean;
  is_sfx: boolean;
  writing_mode: 'vertical' | 'horizontal';
  source_text?: string | null;
  translated_text?: string | null;
}

export interface UpdateRegionInput {
  id: string;
  bbox_x: number;
  bbox_y: number;
  bbox_w: number;
  bbox_h: number;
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
  text_align: 'start' | 'center' | 'end';
  inpaint_mode: 'lama' | 'auto' | 'solid_fill' | 'custom';
  translation_locked: boolean;
  inpaint_locked: boolean;
  region_locked: boolean;
  manual_edited: boolean;
}

export interface MergeRegionsInput {
  page_id: string;
  region_ids: string[];
}

export interface IssueMarkerItem {
  id: string;
  book_id: string;
  page_id: string;
  region_id: string | null;
  pos_x: number | null;
  pos_y: number | null;
  kind: IssueKind;
  note: string;
  state: IssueState;
  created_at: string;
  resolved_at: string | null;
}

export interface CreateIssueMarkerInput {
  book_id: string;
  page_id: string;
  region_id?: string | null;
  pos_x?: number | null;
  pos_y?: number | null;
  kind: IssueKind;
  note: string;
}

export interface UpdateIssueMarkerInput {
  id: string;
  kind: IssueKind;
  note: string;
  state: IssueState;
}
