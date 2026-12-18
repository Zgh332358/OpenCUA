//! UI Automation (IUIAutomation): single-CacheRequest subtree read, password-field skip,
//! and pointer-free element actions (Invoke / Toggle / SelectionItem / Expand / Value / Focus).

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCacheRequest, IUIAutomationElement,
    IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern, IUIAutomationLegacyIAccessiblePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern, IUIAutomationValuePattern, TreeScope_Subtree,
    UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId, UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId,
    UIA_ComboBoxControlTypeId, UIA_ControlTypePropertyId, UIA_DataItemControlTypeId, UIA_EditControlTypeId,
    UIA_ExpandCollapsePatternId, UIA_HyperlinkControlTypeId, UIA_InvokePatternId, UIA_IsEnabledPropertyId,
    UIA_IsOffscreenPropertyId, UIA_IsPasswordPropertyId, UIA_LegacyIAccessiblePatternId, UIA_ListItemControlTypeId,
    UIA_MenuItemControlTypeId, UIA_NamePropertyId, UIA_RadioButtonControlTypeId, UIA_SelectionItemPatternId,
    UIA_SliderControlTypeId, UIA_TabItemControlTypeId, UIA_TextControlTypeId, UIA_TogglePatternId,
    UIA_TreeItemControlTypeId, UIA_ValuePatternId,
};
use windows::core::BSTR;

use crate::types::UiElement;

const MAX_NODES: usize = 1500;
const MAX_DEPTH: usize = 30;
const MAX_ELEMENTS: usize = 300;
const MAX_VALUE_LEN: usize = 200;

fn control_type_name(id: i32) -> &'static str {
    match id {
        x if x == UIA_ButtonControlTypeId.0 => "button",
        x if x == UIA_EditControlTypeId.0 => "edit",
        x if x == UIA_TextControlTypeId.0 => "text",
        x if x == UIA_HyperlinkControlTypeId.0 => "link",
        x if x == UIA_CheckBoxControlTypeId.0 => "checkbox",
        x if x == UIA_RadioButtonControlTypeId.0 => "radio",
        x if x == UIA_ComboBoxControlTypeId.0 => "combobox",
        x if x == UIA_MenuItemControlTypeId.0 => "menuitem",
        x if x == UIA_TabItemControlTypeId.0 => "tabitem",
        x if x == UIA_ListItemControlTypeId.0 => "listitem",
        x if x == UIA_TreeItemControlTypeId.0 => "treeitem",
        x if x == UIA_DataItemControlTypeId.0 => "dataitem",
        x if x == UIA_SliderControlTypeId.0 => "slider",
        _ => "other",
    }
}

fn is_interesting_control(id: i32) -> bool {
    control_type_name(id) != "other"
}

fn map_rect_to_frame(screen_rect: [i32; 4], region: [i32; 4], frame_size: [u32; 2]) -> [i32; 4] {
    let rw = region[2].max(1) as f64;
    let rh = region[3].max(1) as f64;
    let sx = frame_size[0] as f64 / rw;
    let sy = frame_size[1] as f64 / rh;
    let x = ((screen_rect[0] - region[0]) as f64 * sx).round() as i32;
    let y = ((screen_rect[1] - region[1]) as f64 * sy).round() as i32;
    let w = (screen_rect[2] as f64 * sx).round() as i32;
    let h = (screen_rect[3] as f64 * sy).round() as i32;
    [x, y, w, h]
}

struct StoredElement {
    live: IUIAutomationElement,
    is_password: bool,
    name: String,
    control_type_id: i32,
    screen_rect: [i32; 4],
}

/// Pure staleness comparator (shared by live COM re-verification and offline tests).
pub fn check_stale_snapshot(
    expected_name: &str,
    expected_type: i32,
    expected_rect: [i32; 4],
    live_name: &str,
    live_type: i32,
    live_rect: [i32; 4],
    live_enabled: bool,
    live_password: bool,
) -> Result<(), String> {
    if live_password {
        return Err("stale_target: element became a password field".into());
    }
    if !live_enabled {
        return Err("stale_target: element is no longer enabled".into());
    }
    if live_type != expected_type {
        return Err("stale_target: element control type changed since observation".into());
    }
    if live_name != expected_name {
        return Err(format!(
            "stale_target: element name changed ({expected_name:?} -> {live_name:?})"
        ));
    }
    if live_rect[2] <= 0 || live_rect[3] <= 0 {
        return Err("stale_target: element is no longer visible on screen".into());
    }
    let ecx = expected_rect[0] + expected_rect[2] / 2;
    let ecy = expected_rect[1] + expected_rect[3] / 2;
    let lcx = live_rect[0] + live_rect[2] / 2;
    let lcy = live_rect[1] + live_rect[3] / 2;
    if (lcx - ecx).abs() > 48 || (lcy - ecy).abs() > 48 {
        return Err("stale_target: element moved significantly since observation".into());
    }
    Ok(())
}

pub struct UiaBackend {
    uia: IUIAutomation,
    cache: IUIAutomationCacheRequest,
    /// Indexed by `element.id - 1` from the most recent `read_window` call.
    elements: Vec<StoredElement>,
}

impl UiaBackend {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let uia: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(|e| format!("uia create: {e}"))?;
            let cache = uia
                .CreateCacheRequest()
                .map_err(|e| format!("uia cache request: {e}"))?;
            for prop in [
                UIA_BoundingRectanglePropertyId,
                UIA_ControlTypePropertyId,
                UIA_NamePropertyId,
                UIA_AutomationIdPropertyId,
                UIA_IsEnabledPropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_IsPasswordPropertyId,
            ] {
                cache.AddProperty(prop).map_err(|e| format!("uia add prop: {e}"))?;
            }
            cache
                .SetTreeScope(TreeScope_Subtree)
                .map_err(|e| format!("uia tree scope: {e}"))?;
            let cond = uia
                .ControlViewCondition()
                .map_err(|e| format!("uia control view: {e}"))?;
            cache
                .SetTreeFilter(&cond)
                .map_err(|e| format!("uia tree filter: {e}"))?;
            Ok(Self {
                uia,
                cache,
                elements: Vec::new(),
            })
        }
    }

    /// Read interactive UIA elements for a window, mapped to the captured frame coordinates.
    pub fn read_window(
        &mut self,
        hwnd: HWND,
        region: [i32; 4],
        frame_size: [u32; 2],
    ) -> Result<Vec<UiElement>, String> {
        self.elements.clear();
        let root = unsafe { self.uia.ElementFromHandleBuildCache(hwnd, &self.cache) }
            .map_err(|e| format!("uia read window: {e}"))?;
        let mut out = Vec::new();
        let mut visited = 0usize;
        self.walk(&root, false, 0, region, frame_size, &mut visited, &mut out);
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        &mut self,
        el: &IUIAutomationElement,
        under_password: bool,
        depth: usize,
        region: [i32; 4],
        frame_size: [u32; 2],
        visited: &mut usize,
        out: &mut Vec<UiElement>,
    ) {
        if *visited >= MAX_NODES || depth > MAX_DEPTH || out.len() >= MAX_ELEMENTS {
            return;
        }
        *visited += 1;

        unsafe {
            let is_offscreen = el.CachedIsOffscreen().map(|b| b.as_bool()).unwrap_or(false);
            if is_offscreen {
                return;
            }
            let is_password = el.CachedIsPassword().map(|b| b.as_bool()).unwrap_or(true);
            let secret = under_password || is_password;
            let control_type = el.CachedControlType().map(|c| c.0).unwrap_or(0);
            let enabled = el.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(false);
            let name = crate::command_dsl::sanitize_invisible(
                &el.CachedName().map(|s| s.to_string()).unwrap_or_default(),
            );
            let automation_id = el.CachedAutomationId().map(|s| s.to_string()).unwrap_or_default();
            let r = el.CachedBoundingRectangle().unwrap_or_default();
            let w = (r.right - r.left) as i32;
            let h = (r.bottom - r.top) as i32;

            let visible_on_frame = w > 1
                && h > 1
                && (r.right as i32) > region[0]
                && (r.bottom as i32) > region[1]
                && (r.left as i32) < region[0] + region[2]
                && (r.top as i32) < region[1] + region[3];

            if !secret && visible_on_frame && is_interesting_control(control_type) {
                let mut value = None;
                if control_type == UIA_EditControlTypeId.0 || control_type == UIA_ComboBoxControlTypeId.0 {
                    if let Ok(vp) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
                        if let Ok(v) = vp.CurrentValue() {
                            let s = v.to_string();
                            let clipped: String = s.chars().take(MAX_VALUE_LEN).collect();
                            value = Some(clipped);
                        }
                    }
                }
                let screen_rect = [r.left as i32, r.top as i32, w, h];
                let rect = map_rect_to_frame(screen_rect, region, frame_size);
                let id = self.elements.len() + 1;
                self.elements.push(StoredElement {
                    live: el.clone(),
                    is_password: false,
                    name: name.clone(),
                    control_type_id: control_type,
                    screen_rect,
                });
                out.push(UiElement {
                    id,
                    control_type: control_type_name(control_type).to_string(),
                    name,
                    automation_id,
                    value,
                    enabled,
                    rect,
                    screen_rect,
                });
            }

            if depth < MAX_DEPTH && *visited < MAX_NODES {
                if let Ok(children) = el.GetCachedChildren() {
                    let n = children.Length().unwrap_or(0);
                    for i in 0..n {
                        if *visited >= MAX_NODES || out.len() >= MAX_ELEMENTS {
                            break;
                        }
                        if let Ok(child) = children.GetElement(i) {
                            self.walk(&child, secret, depth + 1, region, frame_size, visited, out);
                        }
                    }
                }
            }
        }
    }

    fn get(&self, id: usize) -> Result<&StoredElement, String> {
        let idx = id.checked_sub(1).ok_or("element id is 1-based")?;
        let item = self
            .elements
            .get(idx)
            .ok_or_else(|| format!("stale_target: unknown element #{id}"))?;
        if item.is_password {
            return Err("refusing to act on a password field".into());
        }
        // Re-verify live COM properties right before acting (Freefall `stale_target` defense)
        unsafe {
            let live_pwd = item.live.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(false);
            let live_enabled = item.live.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(true);
            let live_type = item
                .live
                .CurrentControlType()
                .map(|c| c.0)
                .unwrap_or(item.control_type_id);
            let live_name = item
                .live
                .CurrentName()
                .map(|s| crate::command_dsl::sanitize_invisible(&s.to_string()))
                .unwrap_or_else(|_| item.name.clone());
            let live_rect = item
                .live
                .CurrentBoundingRectangle()
                .map(|r| [r.left as i32, r.top as i32, (r.right - r.left) as i32, (r.bottom - r.top) as i32])
                .unwrap_or(item.screen_rect);

            check_stale_snapshot(
                &item.name,
                item.control_type_id,
                item.screen_rect,
                &live_name,
                live_type,
                live_rect,
                live_enabled,
                live_pwd,
            )
            .map_err(|e| format!("{e} (#{id})"))?;
        }
        Ok(item)
    }

    pub fn press(&self, id: usize) -> Result<&'static str, String> {
        let el = &self.get(id)?.live;
        unsafe {
            if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                p.Invoke().map_err(|e| format!("uia invoke: {e}"))?;
                return Ok("uia-invoke");
            }
            if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
                p.Toggle().map_err(|e| format!("uia toggle: {e}"))?;
                return Ok("uia-toggle");
            }
            if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
                p.Select().map_err(|e| format!("uia select: {e}"))?;
                return Ok("uia-select");
            }
            if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId) {
                p.Expand().map_err(|e| format!("uia expand: {e}"))?;
                return Ok("uia-expand");
            }
            if let Ok(p) =
                el.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId)
            {
                p.DoDefaultAction()
                    .map_err(|e| format!("uia default action: {e}"))?;
                return Ok("uia-default");
            }
        }
        Err(format!("element #{id} supports no clickable UIA pattern"))
    }

    pub fn focus(&self, id: usize) -> Result<&'static str, String> {
        let el = &self.get(id)?.live;
        unsafe { el.SetFocus() }.map_err(|e| format!("uia focus: {e}"))?;
        Ok("uia-focus")
    }

    pub fn set_value(&self, id: usize, text: &str) -> Result<&'static str, String> {
        let el = &self.get(id)?.live;
        unsafe {
            let p = el
                .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .map_err(|_| format!("element #{id} does not support ValuePattern"))?;
            if p.CurrentIsReadOnly().map(|b| b.as_bool()).unwrap_or(true) {
                return Err(format!("element #{id} is read-only"));
            }
            p.SetValue(&BSTR::from(text))
                .map_err(|e| format!("uia set value: {e}"))?;
        }
        Ok("uia-value")
    }
}
