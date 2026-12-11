//! PDF 页面几何校验：跟踪内容流的图形状态矩阵，核对唯一 `Do` 的目标资源与整页覆盖范围。
//! 只有能证明「抽取出的位图 == 页面外观」时才放行，无法确认等价一律拒绝

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, ObjectId, Object};

use crate::error::{AppError, AppResult};
use crate::media::pdf_budget::{read_page_content_bounded, MAX_CONTENT_DRAWS, MAX_GSTATE_DEPTH};

/// 沿 Parent 链继承查找的层数上限（防环）
const MAX_INHERIT_DEPTH: usize = 16;

/// 行优先 3×2 仿射矩阵 `[a b c d e f]`
#[derive(Clone, Copy)]
struct Matrix {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
}

impl Matrix {
    const IDENTITY: Matrix = Matrix {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    /// `cm` 为右乘：`CTM' = M × CTM`（`self` 为当前 CTM，`m` 为 cm 给出的矩阵）
    fn concat(self, m: &Matrix) -> Matrix {
        Matrix {
            a: m.a * self.a + m.b * self.c,
            b: m.a * self.b + m.b * self.d,
            c: m.c * self.a + m.d * self.c,
            d: m.c * self.b + m.d * self.d,
            e: m.e * self.a + m.f * self.c + self.e,
            f: m.e * self.b + m.f * self.d + self.f,
        }
    }

    fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    /// 矩阵线性部分的整体幅值，用作「是否为零」的相对容差基准
    fn magnitude(&self) -> f64 {
        self.a.abs().max(self.b.abs()).max(self.c.abs()).max(self.d.abs()).max(1.0)
    }
}

fn as_f64(obj: &Object) -> Option<f64> {
    obj.as_float()
        .ok()
        .map(f64::from)
        .or_else(|| obj.as_i64().ok().map(|v| v as f64))
        .filter(|v| v.is_finite())
}

fn parse_cm(op: &Operation) -> Option<Matrix> {
    if op.operands.len() != 6 {
        return None;
    }
    let mut v = [0.0_f64; 6];
    for (i, operand) in op.operands.iter().enumerate() {
        v[i] = as_f64(operand)?;
    }
    Some(Matrix {
        a: v[0],
        b: v[1],
        c: v[2],
        d: v[3],
        e: v[4],
        f: v[5],
    })
}

fn parse_rect(obj: &Object) -> Option<[f64; 4]> {
    let arr = obj.as_array().ok()?;
    if arr.len() != 4 {
        return None;
    }
    let mut rect = [0.0_f64; 4];
    for (i, operand) in arr.iter().enumerate() {
        rect[i] = as_f64(operand)?;
    }
    Some(rect)
}

/// 沿 Parent 链查找页面节点继承的字典条目（间接引用已解开）
fn inherited<'a>(doc: &'a Document, page_id: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut cur = Some(page_id);
    for _ in 0..MAX_INHERIT_DEPTH {
        let id = cur?;
        let dict = doc.get_dictionary(id).ok()?;
        if let Ok(obj) = dict.get_deref(key, doc) {
            return Some(obj);
        }
        cur = dict.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
    }
    None
}

fn reject(page_num: u32, what: impl std::fmt::Display) -> AppError {
    AppError::Validation(format!("PDF 第 {page_num} 页{what}，请转为图片或 CBZ 后导入"))
}

/// 页面有效区域（MediaBox）。CropBox 与 MediaBox 不一致说明页面被裁切，
/// 整张位图会带上裁切框外的内容，无法与页面外观等价
fn effective_page_box(doc: &Document, page_id: ObjectId, page_num: u32) -> AppResult<[f64; 4]> {
    let media = inherited(doc, page_id, b"MediaBox")
        .and_then(parse_rect)
        .ok_or_else(|| reject(page_num, "缺少可解析的 MediaBox，无法确认整页等价"))?;
    if let Some(crop) = inherited(doc, page_id, b"CropBox").and_then(parse_rect) {
        let drift = (0..4).map(|i| (crop[i] - media[i]).abs()).fold(0.0_f64, f64::max);
        if drift > 0.5 {
            return Err(reject(page_num, "的 CropBox 与 MediaBox 不一致（页面存在裁切留白），无法无损单图抽取"));
        }
    }
    Ok(media)
}

/// 页面生效的 XObject 字典（Resources 可沿 Parent 链继承）
pub(crate) fn inherited_xobject_dict<'a>(doc: &'a Document, page_id: ObjectId) -> Option<&'a Dictionary> {
    let resources = inherited(doc, page_id, b"Resources")?.as_dict().ok()?;
    resources.get_deref(b"XObject", doc).ok()?.as_dict().ok()
}

/// 页面生效的 XObject 字典，必须恰好声明一个资源
fn page_xobject_dict<'a>(doc: &'a Document, page_id: ObjectId, page_num: u32) -> AppResult<&'a Dictionary> {
    let xobjects = inherited_xobject_dict(doc, page_id)
        .ok_or_else(|| reject(page_num, "缺少页面资源字典或图像资源（非单整页位图 PDF）"))?;
    if xobjects.len() != 1 {
        return Err(reject(page_num, format!("包含 {} 个 XObject 资源（仅支持单整页位图 PDF）", xobjects.len())));
    }
    Ok(xobjects)
}

/// 页面注解（批注外观、表单控件）会叠加在页面内容之上，同样破坏「位图 == 页面外观」
fn has_annotations(doc: &Document, page_id: ObjectId) -> bool {
    match inherited(doc, page_id, b"Annots") {
        None => false,
        Some(obj) => obj.as_array().map(|a| !a.is_empty()).unwrap_or(true),
    }
}

/// 位图必须以轴对齐（允许 90° 整数倍旋转）、等比、铺满页面的方式绘出。
/// 返回位图在页面上相对自身像素方向的逆时针旋转角（0 / 90 / 180 / 270），调用方据此把抽取结果旋正
fn verify_full_page_coverage(ctm: Matrix, page_box: [f64; 4], image_size: (i64, i64), page_num: u32) -> AppResult<i64> {
    let (llx, urx) = (page_box[0].min(page_box[2]), page_box[0].max(page_box[2]));
    let (lly, ury) = (page_box[1].min(page_box[3]), page_box[1].max(page_box[3]));
    let (page_w, page_h) = (urx - llx, ury - lly);
    if page_w <= 0.0 || page_h <= 0.0 {
        return Err(reject(page_num, "的 MediaBox 尺寸无效"));
    }
    // 斜切或任意角度旋转后位图与页面外观不再逐像素等价
    let tol = 1e-6 * ctm.magnitude();
    let upright = ctm.b.abs() <= tol && ctm.c.abs() <= tol;
    let quarter_turned = ctm.a.abs() <= tol && ctm.d.abs() <= tol;
    if !upright && !quarter_turned {
        return Err(reject(page_num, "的位图被斜切或任意角度旋转，无法无损单图抽取"));
    }
    let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|(x, y)| ctm.apply(x, y));
    let (mut ix0, mut iy0, mut ix1, mut iy1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (x, y) in corners {
        ix0 = ix0.min(x);
        iy0 = iy0.min(y);
        ix1 = ix1.max(x);
        iy1 = iy1.max(y);
    }
    if ix1 - ix0 < 1.0 || iy1 - iy0 < 1.0 {
        return Err(reject(page_num, "的位图绘制区域退化"));
    }
    // PDF 图像空间的 x 轴对应像素列、y 轴对应像素行（自下而上）。轴方向一旦与旋转不符即为镜像翻转，
    // 抽取出的原始像素无法仅靠旋转还原成页面外观
    let mirrored = reject(page_num, "的位图被镜像翻转，无法无损单图抽取");
    let rotation = if upright {
        match (ctm.a > 0.0, ctm.d > 0.0) {
            (true, true) => 0,
            (false, false) => 180,
            _ => return Err(mirrored),
        }
    } else {
        match (ctm.b > 0.0, ctm.c < 0.0) {
            (true, true) => 90,
            (false, false) => 270,
            _ => return Err(mirrored),
        }
    };
    let edge_tol = 0.5_f64.max(ctm.magnitude() * 1e-3);
    if ix0 < llx - edge_tol || iy0 < lly - edge_tol || ix1 > urx + edge_tol || iy1 > ury + edge_tol {
        return Err(reject(page_num, "的位图超出页面边界，直接抽取会暴露被裁切的内容"));
    }
    if ix0 > llx + edge_tol || iy0 > lly + edge_tol || ix1 < urx - edge_tol || iy1 < ury - edge_tol {
        let overlap = (ix1.min(urx) - ix0.max(llx)).max(0.0) * (iy1.min(ury) - iy0.max(lly)).max(0.0);
        let ratio = overlap / (page_w * page_h) * 100.0;
        return Err(reject(page_num, format!("的位图仅覆盖约 {ratio:.0}% 的页面区域，非整页等价")));
    }
    // 图像 x/y 轴在页面上的映射长度之比须等于像素宽高比，否则页面被非等比拉伸
    let axis_x = ctm.a.hypot(ctm.b);
    let axis_y = ctm.c.hypot(ctm.d);
    let pixel_ratio = (image_size.0.max(1) as f64) / (image_size.1.max(1) as f64);
    if ((axis_x / axis_y) / pixel_ratio - 1.0).abs() > 0.02 {
        return Err(reject(page_num, "的位图与页面宽高比不一致（存在非等比拉伸），无法无损单图抽取"));
    }
    Ok(rotation)
}

/// 校验页面是「一幅图像铺满整页」：唯一一次 `Do` 必须命中给定的图像资源（Form XObject 等一律拒绝），
/// 无可见文字、矢量、剪裁与内联图像合成，无叠加注解，且绘制范围铺满整个页面。
/// 这是直接抽取嵌入位图而不经渲染的前提；任何无法证明等价的情况都返回错误。
/// 返回该图像在页面上相对自身像素方向的逆时针旋转角（0 / 90 / 180 / 270）
pub fn verify_page_is_single_full_page_image(
    doc: &Document,
    page_id: ObjectId,
    page_num: u32,
    image: ObjectId,
    image_size: (i64, i64),
) -> AppResult<i64> {
    if has_annotations(doc, page_id) {
        return Err(reject(page_num, "包含批注或表单控件，页面外观不等同于单幅位图"));
    }
    let page_box = effective_page_box(doc, page_id, page_num)?;
    let xobjects = page_xobject_dict(doc, page_id, page_num)?;
    // 内容流解压带长度上限：lopdf 的 get_page_content 是完整解压后才返回，事后检查拦不住分配
    let raw = read_page_content_bounded(doc, page_id, page_num)?;
    let content = Content::decode(&raw).map_err(|e| AppError::Pdf(format!("解析 PDF 第 {page_num} 页内容流失败: {e}")))?;

    let mut ctm_stack = vec![Matrix::IDENTITY];
    // 文本渲染模式：BT 会重置，只有显式 3 Tr（不可见）的文本才允许与位图叠加
    let mut text_render = 0_i64;
    let mut draws: Vec<(&[u8], Matrix)> = Vec::new();
    for op in &content.operations {
        match op.operator.as_str() {
            "q" => {
                // 规范只要求阅读器支持 28 层嵌套；深得不正常的内容流也没法再可靠核对整页等价。
                // 栈底那一层是基准状态，不算嵌套
                if ctm_stack.len() > MAX_GSTATE_DEPTH {
                    return Err(reject(page_num, "的图形状态嵌套（q）过深"));
                }
                ctm_stack.push(*ctm_stack.last().unwrap_or(&Matrix::IDENTITY));
            }
            "Q" => {
                if ctm_stack.len() > 1 {
                    ctm_stack.pop();
                }
            }
            "cm" => {
                let matrix = parse_cm(op).ok_or_else(|| reject(page_num, "包含无法解析的坐标变换（cm）"))?;
                if let Some(top) = ctm_stack.last_mut() {
                    *top = top.concat(&matrix);
                }
            }
            "BT" => text_render = 0,
            "Tr" => text_render = op.operands.first().and_then(|o| o.as_i64().ok()).unwrap_or(0),
            "Do" => {
                let name = op
                    .operands
                    .first()
                    .and_then(|o| o.as_name().ok())
                    .ok_or_else(|| reject(page_num, "的 Do 缺少资源名操作数"))?;
                draws.push((name, *ctm_stack.last().unwrap_or(&Matrix::IDENTITY)));
                // 内容流长度有界，但 Do 的条数仍可能很大（这条流里全是 Do）：中途止损，
                // 正常页面一次 Do 就会在后面被「恰好一次」的判定放行
                if draws.len() > MAX_CONTENT_DRAWS {
                    return Err(reject(page_num, format!("执行了超过 {MAX_CONTENT_DRAWS} 次图像绘制（Do），非单次整页位图")));
                }
            }
            "Tj" | "TJ" | "'" | "\"" if text_render != 3 => {
                return Err(reject(page_num, "包含叠加可见文字（非单图或双层不可见检索层）"));
            }
            "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "sh" | "BI" | "ID" | "EI" => {
                return Err(reject(page_num, format!("包含矢量绘制或内联图像合成操作（{}）", op.operator)));
            }
            "gs" | "BDC" => return Err(reject(page_num, "包含外部图形状态或条件内容，无法确认整页等价")),
            "W" | "W*" => return Err(reject(page_num, "包含剪裁路径（W n），无法确认整页等价")),
            _ => {}
        }
    }
    if draws.len() != 1 {
        return Err(reject(page_num, format!("执行了 {} 次图像绘制（Do），非单次整页位图", draws.len())));
    }
    let (name, ctm) = draws[0];
    let name_str = String::from_utf8_lossy(name);
    let declared = xobjects
        .get(name)
        .ok()
        .ok_or_else(|| reject(page_num, format!("的 Do 引用资源 /{name_str} 未在页面 XObject 中声明")))?;
    let declared_ref = declared
        .as_reference()
        .map_err(|_| reject(page_num, "的图像资源不是间接引用对象"))?;
    if declared_ref != image {
        return Err(reject(page_num, "的 Do 目标与页面唯一图像资源不一致（含 Form XObject 等非位图资源）"));
    }
    verify_full_page_coverage(ctm, page_box, image_size, page_num)
}
