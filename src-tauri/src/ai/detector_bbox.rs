/// 将气泡排版外接框按气泡内接安全区适度扩展，使译文拥有接近原文/气泡的排版空间，
/// 同时始终完整包含原始 `text_box`，且绝不扩大外部擦除掩膜。
pub fn expand_region_bbox(
    text_box: [f32; 4],
    bubble_box: Option<[f32; 4]>,
    solo_in_bubble: bool,
) -> [f32; 4] {
    // 非有限分量按 0 处理：NaN 会让下方 clamp 的下界变成 NaN 而 panic
    let text_box = text_box.map(|v| if v.is_finite() { v } else { 0.0 });
    let bubble_box = bubble_box.map(|bb| bb.map(|v| if v.is_finite() { v } else { 0.0 }));
    let tx0 = text_box[0].clamp(0.0, 1.0);
    let ty0 = text_box[1].clamp(0.0, 1.0);
    // 下界封顶到 1.0：框贴右 / 下边缘时 tx0 + 0.002 会超过上界而 panic
    let tx1 = (text_box[0] + text_box[2].max(0.002)).clamp((tx0 + 0.002).min(1.0), 1.0);
    let ty1 = (text_box[1] + text_box[3].max(0.002)).clamp((ty0 + 0.002).min(1.0), 1.0);
    let tw = tx1 - tx0;
    let th = ty1 - ty0;

    let pad_x = (tw * 0.10).max(0.004);
    let pad_y = (th * 0.08).max(0.004);
    let mut x0 = (tx0 - pad_x).max(0.0);
    let mut y0 = (ty0 - pad_y).max(0.0);
    let mut x1 = (tx1 + pad_x).min(1.0);
    let mut y1 = (ty1 + pad_y).min(1.0);

    if let Some(bb) = bubble_box {
        let bx0 = bb[0].clamp(0.0, 1.0);
        let by0 = bb[1].clamp(0.0, 1.0);
        let bx1 = (bb[0] + bb[2].max(0.004)).clamp((bx0 + 0.004).min(1.0), 1.0);
        let by1 = (bb[1] + bb[3].max(0.004)).clamp((by0 + 0.004).min(1.0), 1.0);
        let bw = bx1 - bx0;
        let bh = by1 - by0;

        if solo_in_bubble {
            // 气泡安全内接区（四周各留 12% 弧边留白，避免压到椭圆黑边），独框时适度向安全区扩展
            let sx0 = (bx0 + bw * 0.12).min(tx0);
            let sy0 = (by0 + bh * 0.12).min(ty0);
            let sx1 = (bx1 - bw * 0.12).max(tx1);
            let sy1 = (by1 - bh * 0.12).max(ty1);

            let sw = (sx1 - sx0).max(tw);
            let sh = (sy1 - sy0).max(th);
            let mut target_w = (x1 - x0).max(sw * 0.78).min(sw);
            let mut target_h = (y1 - y0).max(sh * 0.78).min(sh);

            // 保持原文本框主方向：防止单列竖排框在圆形或宽椭圆气泡内被扩成横排
            if tw <= th * 1.05 && target_w > target_h * 1.05 {
                target_w = (target_h * 1.05).max(tw).min(sw);
            } else if tw > th * 1.15 && target_h > target_w / 1.15 {
                target_h = (target_w / 1.15).max(th).min(sh);
            }

            // 同宽或同高时，半宽加减的舍入可使下限反超上限一个 ULP。
            let center = |preferred: f32, lo: f32, hi: f32, size: f32| {
                let left = hi - size * 0.5;
                let right = lo + size * 0.5;
                if left > right { (lo + hi) * 0.5 } else { preferred.clamp(left, right) }
            };
            let cx = center((sx0 + sx1) * 0.5, tx0, tx1, target_w);
            let cy = center((sy0 + sy1) * 0.5, ty0, ty1, target_h);

            x0 = (cx - target_w * 0.5).max(sx0).min(tx0);
            x1 = (cx + target_w * 0.5).min(sx1).max(tx1);
            y0 = (cy - target_h * 0.5).max(sy0).min(ty0);
            y1 = (cy + target_h * 0.5).min(sy1).max(ty1);
        } else {
            // 同气泡多框场景：适度扩展并限制在气泡外边界内，不挤占同气泡兄弟框
            x0 = x0.max(bx0).min(tx0);
            y0 = y0.max(by0).min(ty0);
            x1 = x1.min(bx1).max(tx1);
            y1 = y1.min(by1).max(ty1);
        }
    }

    x0 = x0.min(tx0).clamp(0.0, 0.995);
    y0 = y0.min(ty0).clamp(0.0, 0.995);
    x1 = x1.max(tx1).clamp(x0 + 0.002, 1.0);
    y1 = y1.max(ty1).clamp(y0 + 0.002, 1.0);
    [x0, y0, x1 - x0, y1 - y0]
}
