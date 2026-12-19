use agent_buddy_protocol::ScreenRect;

/// Derive a screen-space typing highlight [`ScreenRect`] for `dcc-buddy`'s
/// `.afield` box from Win32 `GetGUIThreadInfo` caret and focused-control rects.
///
/// - When a real caret (`caret_screen_rect`) is present inside a compact
///   single-line control, uses the control's full bounds.
/// - When a real caret is present inside a multiline editor (e.g. Notepad,
///   Maya Script Editor, Houdini Python Shell), snaps a crisp active-line box
///   onto the caret's Y line clamped horizontally inside the control.
/// - When no native Win32 caret is exposed (e.g. Chromium / VS Code / custom
///   Qt widgets), falls back to the focused control's window rect.

pub(crate) fn typing_rect_from_gui_info(
    caret_screen_rect: Option<[i32; 4]>,
    caret_window_rect: Option<[i32; 4]>,
    focus_window_rect: Option<[i32; 4]>,
    text_len: usize,
) -> Option<ScreenRect> {
    let valid_rect = |r: [i32; 4]| (r[2] > r[0] && r[3] > r[1]).then_some(r);
    let container = caret_window_rect
        .and_then(valid_rect)
        .or_else(|| focus_window_rect.and_then(valid_rect));

    if let Some([cl, ct, cr, cb]) = caret_screen_rect {
        let caret_w = cr.saturating_sub(cl);
        let caret_h = cb.saturating_sub(ct);
        if caret_h > 0 {
            if let Some([rl, rt, rr, rb]) = container {
                let ctrl_w = rr.saturating_sub(rl);
                let ctrl_h = rb.saturating_sub(rt);
                let single_line_limit = caret_h.saturating_mul(3).clamp(44, 72);
                if ctrl_h <= single_line_limit {
                    return Some(ScreenRect {
                        x: f64::from(rl),
                        y: f64::from(rt),
                        width: f64::from(ctrl_w),
                        height: f64::from(ctrl_h),
                    });
                }
            }

            const PAD_Y: i32 = 6;
            const PAD_X: i32 = 12;
            let mut line_h = caret_h.saturating_add(PAD_Y * 2).clamp(26, 56);
            let mut line_y = ct.saturating_sub(line_h.saturating_sub(caret_h) / 2);
            let est_chars = i32::try_from(text_len.min(64)).unwrap_or(64);
            let desired_w = (est_chars * 10 + 96).clamp(180, 460);
            let mut box_w = desired_w.max(caret_w.saturating_add(PAD_X * 2));
            let mut box_x = cl.saturating_sub(PAD_X);

            if let Some([rl, rt, rr, rb]) = container {
                let inner_l = rl.saturating_add(4);
                let inner_r = rr.saturating_sub(4);
                if inner_r > inner_l {
                    let avail_w = inner_r.saturating_sub(inner_l);
                    box_w = box_w.min(avail_w);
                    let max_x = inner_r.saturating_sub(box_w).max(inner_l);
                    box_x = box_x.clamp(inner_l, max_x);
                }
                let avail_h = rb.saturating_sub(rt);
                if avail_h > 0 {
                    line_h = line_h.min(avail_h);
                    let max_y = rb.saturating_sub(line_h).max(rt);
                    line_y = line_y.clamp(rt, max_y);
                }
            }

            return Some(ScreenRect {
                x: f64::from(box_x),
                y: f64::from(line_y),
                width: f64::from(box_w),
                height: f64::from(line_h),
            });
        }
    }

    focus_window_rect
        .and_then(valid_rect)
        .or_else(|| caret_window_rect.and_then(valid_rect))
        .map(|[rl, rt, rr, rb]| ScreenRect {
            x: f64::from(rl),
            y: f64::from(rt),
            width: f64::from(rr.saturating_sub(rl)),
            height: f64::from(rb.saturating_sub(rt)),
        })
}
