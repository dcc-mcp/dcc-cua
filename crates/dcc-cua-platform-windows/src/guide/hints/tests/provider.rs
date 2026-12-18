//! Windowless raw UIA fragment owned by this test. No HWND, attachment or input.
use super::*;
use dcc_cua_protocol::guide::NavigationProfile;
use windows::Win32::System::{
    Com::SAFEARRAY,
    Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement},
    Variant::VT_I4,
};
use windows::core::{Error, IUnknown, Interface, implement};
mod find;

#[test]
fn workbench_auto_rejects_a_conflicting_accessible_action() -> Result<()> {
    with_uia(|u| {
        let allowed = crate::guide::automatic::structure::unqualified_entry(u)?;
        let exact = condition(u, 1, std::process::id() as i32, false)?;
        let test = unsafe { u.CreateAndCondition(&exact, &allowed)? };
        for help in ["创建智能机器人", "编辑", "发送", "授权", "聊天", "配置"] {
            assert_eq!(
                find::query(
                    &Node::root(
                        TAB,
                        &[Control {
                            help,
                            invoke: true,
                            ..BOT
                        }]
                    ),
                    &test
                )?,
                Match::Missing
            );
        }
        assert_eq!(
            find::query(
                &Node::root(
                    TAB,
                    &[Control {
                        help: "智能机器人",
                        invoke: true,
                        ..BOT
                    }]
                ),
                &test
            )?,
            Match::Unique(SECOND)
        );
        Ok(())
    })
}

#[test]
fn workbench_auto_uia_requires_positive_landmarks_and_actionable_cards() -> Result<()> {
    use crate::guide::automatic::structure::{app_panel, card_role, page_landmark};
    with_uia(|u| {
        let page = page_landmark(u)?;
        let apps = app_panel(u)?;
        let action = card_role(u)?;
        let doc = Control {
            role: UIA_DocumentControlTypeId,
            ..TAB
        };
        let panel = Control::new(UIA_ListControlTypeId, "全部应用", WORKBENCH);
        let opener = Control {
            invoke: true,
            ..BOT
        };
        for item in [doc, TAB] {
            assert_eq!(
                find::query(&Node::root(item, &[BOT]), &page)?,
                Match::Unique(WORKBENCH)
            );
        }
        for item in [
            Control {
                name: "工作台设置",
                ..doc
            },
            Control {
                role: UIA_TabItemControlTypeId,
                ..doc
            },
            OPEN,
        ] {
            assert_eq!(find::query(&Node::root(item, &[]), &page)?, Match::Missing);
        }
        assert_eq!(
            find::query(&Node::root(doc, &[panel]), &apps)?,
            Match::Unique(WORKBENCH)
        );
        for item in [
            Control {
                name: "应用管理",
                ..panel
            },
            Control {
                role: UIA_TextControlTypeId,
                ..panel
            },
        ] {
            assert_eq!(
                find::query(&Node::root(doc, &[item]), &apps)?,
                Match::Missing
            );
        }
        assert_eq!(
            find::query(&Node::root(panel, &[BOT]), &action)?,
            Match::Missing
        );
        assert_eq!(
            find::query(&Node::root(panel, &[opener]), &action)?,
            Match::Unique(SECOND)
        );
        assert_eq!(
            find::query(&Node::root(panel, &[opener, opener]), &action)?,
            Match::Ambiguous
        );
        Ok(())
    })
}

const RAIL: [i32; 4] = [-1270, 32, 96, 770];
const WORKBENCH: [i32; 4] = [-1150, 64, 940, 740];
const FIRST: [i32; 4] = [-1260, 110, 60, 48];
const SECOND: [i32; 4] = [-1010, 201, 140, 70];

#[derive(Clone, Copy)]
struct Control {
    role: UIA_CONTROLTYPE_ID,
    name: &'static str,
    bounds: [i32; 4],
    password: bool,
    selected: Option<bool>,
    invoke: bool,
    help: &'static str,
    null_name: bool,
}

impl Control {
    const fn new(role: UIA_CONTROLTYPE_ID, name: &'static str, bounds: [i32; 4]) -> Self {
        Self {
            role,
            name,
            bounds,
            password: false,
            selected: None,
            invoke: false,
            help: "",
            null_name: false,
        }
    }
}

const NAV: Control = Control::new(UIA_ToolBarControlTypeId, "导航栏", RAIL);
const TAB: Control = Control::new(UIA_TabControlTypeId, "工作台", WORKBENCH);
const OPEN: Control = Control::new(UIA_ButtonControlTypeId, "工作台", FIRST);
const BOT: Control = Control::new(UIA_HyperlinkControlTypeId, "智能机器人", SECOND);

// Each fragment is root -> one container -> zero or more leaf siblings.
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot
)]
struct Node {
    instance: i32,
    items: std::sync::Arc<[Control]>,
    index: usize,
}

impl Node {
    fn root(parent: Control, children: &[Control]) -> IRawElementProviderSimple {
        let mut items = vec![Control::new(UIA_PaneControlTypeId, "", WINDOW), parent];
        items.extend_from_slice(children);
        static NEXT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(1);
        Self {
            items: items.into(),
            index: 0,
            instance: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
        .into()
    }
    fn at(&self, index: usize) -> Self {
        Self {
            items: self.items.clone(),
            index,
            instance: self.instance,
        }
    }
}

impl IRawElementProviderSimple_Impl for Node_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }
    fn GetPatternProvider(&self, id: UIA_PATTERN_ID) -> Result<IUnknown> {
        let control = self.items[self.index];
        if id == UIA_SelectionItemPatternId
            && let Some(selected) = control.selected
        {
            let p: ISelectionItemProvider = Selection(selected).into();
            return p.cast();
        }
        if id == UIA_InvokePatternId && control.invoke {
            let p: IInvokeProvider = InertAction.into();
            return p.cast();
        }
        Err(Error::empty())
    }
    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        Err(Error::empty())
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let item = self.items[self.index];
        Ok(
            if property == UIA_NamePropertyId && item.name.is_empty() && !item.null_name {
                // A provider can distinguish an allocated empty BSTR from a null BSTR.
                unsafe { windows::Win32::Foundation::SysAllocStringLen(Some(&[])).into() }
            } else if property == UIA_NamePropertyId {
                item.name.into()
            } else if property == UIA_HelpTextPropertyId {
                item.help.into()
            } else if property == UIA_ControlTypePropertyId {
                item.role.0.into()
            } else if property == UIA_ProcessIdPropertyId {
                (std::process::id() as i32).into()
            } else if property == UIA_IsPasswordPropertyId {
                item.password.into()
            } else if property == UIA_IsOffscreenPropertyId {
                false.into()
            } else if [
                UIA_IsControlElementPropertyId,
                UIA_IsContentElementPropertyId,
                UIA_IsEnabledPropertyId,
            ]
            .contains(&property)
            {
                true.into()
            } else {
                VARIANT::default()
            },
        )
    }
}

impl IRawElementProviderFragment_Impl for Node_Impl {
    fn Navigate(&self, d: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let i = self.index;
        let last = self.items.len() - 1;
        let index = if d == NavigateDirection_Parent && i > 0 {
            usize::from(i > 1)
        } else if i < 2 && i < last && d == NavigateDirection_FirstChild {
            i + 1
        } else if i < 2 && i < last && d == NavigateDirection_LastChild {
            if i == 0 { 1 } else { last }
        } else if i >= 2 && i < last && d == NavigateDirection_NextSibling {
            i + 1
        } else if i > 2 && d == NavigateDirection_PreviousSibling {
            i - 1
        } else {
            return Err(Error::empty());
        };
        Ok(self.at(index).into())
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let id = [
            42i32,
            std::process::id() as i32,
            self.instance,
            self.index as i32,
        ];
        // SAFETY: write only I4s inside this vector. Ownership passes to UIA on success.
        unsafe {
            let array = SafeArrayCreateVector(VT_I4, 0, id.len() as u32);
            if array.is_null() {
                return Err(windows::Win32::Foundation::E_OUTOFMEMORY.into());
            }
            for (i, num) in id.iter().enumerate() {
                if let Err(error) =
                    SafeArrayPutElement(array, &(i as i32), std::ptr::from_ref(num).cast())
                {
                    let _ = SafeArrayDestroy(array);
                    return Err(error);
                }
            }
            Ok(array)
        }
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let [x, y, w, h] = self.items[self.index].bounds;
        Ok(UiaRect {
            left: x.into(),
            top: y.into(),
            width: w.into(),
            height: h.into(),
        })
    }
    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }
    fn SetFocus(&self) -> Result<()> {
        Err(windows::Win32::Foundation::E_NOTIMPL.into())
    }
    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.at(0).into())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Node_Impl {
    fn ElementProviderFromPoint(&self, _: f64, _: f64) -> Result<IRawElementProviderFragment> {
        Err(Error::empty())
    }
    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        Err(Error::empty())
    }
}

// Providers expose queryable capability flags but no working mutations.
#[implement(ISelectionItemProvider)]
struct Selection(bool);
impl ISelectionItemProvider_Impl for Selection_Impl {
    fn Select(&self) -> Result<()> {
        Err(windows::Win32::Foundation::E_ACCESSDENIED.into())
    }
    fn AddToSelection(&self) -> Result<()> {
        self.Select()
    }
    fn RemoveFromSelection(&self) -> Result<()> {
        self.Select()
    }
    fn IsSelected(&self) -> Result<windows::Win32::Foundation::BOOL> {
        Ok(self.0.into())
    }
    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        Err(Error::empty())
    }
}
#[implement(IInvokeProvider)]
struct InertAction;
impl IInvokeProvider_Impl for InertAction_Impl {
    fn Invoke(&self) -> Result<()> {
        Err(windows::Win32::Foundation::E_ACCESSDENIED.into())
    }
}

fn with_uia(test: impl FnOnce(&IUIAutomation2) -> Result<()>) -> Result<()> {
    static PROVIDERS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _serial = PROVIDERS.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: every COM object is released before the thread leaves its apartment.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _guard = Apartment;
        let u: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        test(&u)
    }
}

fn condition(
    u: &IUIAutomation2,
    index: usize,
    pid: i32,
    include_hints: bool,
) -> Result<IUIAutomationCondition> {
    let targets = NavigationProfile::WecomWorkbenchRobot.targets();
    let target = &targets[index];
    let strict = scoped_condition(u, target, pid, true)?;
    if include_hints {
        broad(u, &target.name, pid, &strict)
    } else {
        Ok(strict)
    }
}

#[test]
fn windows_uia_finds_both_steps_only_on_the_expected_page() -> Result<()> {
    with_uia(|uia| {
        let pid = std::process::id() as i32;
        let first = condition(uia, 0, pid, false)?;
        let second = condition(uia, 1, pid, false)?;
        let before = Node::root(NAV, &[OPEN]);
        assert_eq!(find::query(&before, &second)?, Match::Missing);
        assert_eq!(find::query(&before, &first)?, Match::Unique(FIRST));
        let after = Node::root(TAB, &[BOT]);
        assert_eq!(find::query(&after, &first)?, Match::Missing);
        assert_eq!(find::query(&after, &second)?, Match::Unique(SECOND));
        Ok(())
    })
}

#[test]
fn windows_uia_rejects_duplicates_missing_password_and_wrong_pid() -> Result<()> {
    with_uia(|uia| {
        let pid = std::process::id() as i32;
        let strict = condition(uia, 0, pid, false)?;
        let duplicate = Control {
            bounds: [-1260, 180, 60, 48],
            ..OPEN
        };
        assert_eq!(
            find::query(&Node::root(NAV, &[OPEN, duplicate]), &strict)?,
            Match::Ambiguous
        );
        assert_eq!(find::query(&Node::root(NAV, &[]), &strict)?, Match::Missing);
        assert_eq!(
            find::query(
                &Node::root(
                    NAV,
                    &[Control {
                        password: true,
                        ..OPEN
                    }]
                ),
                &strict
            )?,
            Match::Missing
        );
        assert_eq!(
            find::query(
                &Node::root(NAV, &[OPEN]),
                &condition(uia, 0, pid ^ 1, false)?
            )?,
            Match::Missing
        );
        Ok(())
    })
}

#[test]
fn windows_uia_text_label_is_not_an_action() -> Result<()> {
    with_uia(|uia| {
        for (index, parent, button) in [(0, NAV, OPEN), (1, TAB, BOT)] {
            let pid = std::process::id() as i32;
            let label = Control {
                role: UIA_TextControlTypeId,
                ..button
            };
            let root = Node::root(parent, &[label]);
            assert_eq!(
                find::query(&root, &condition(uia, index, pid, false)?)?,
                Match::Missing
            );
            assert_eq!(
                find::query(&root, &condition(uia, index, pid, true)?)?,
                Match::Unique(label.bounds)
            );
        }
        Ok(())
    })
}

#[test]
fn windows_uia_workbench_requires_selection_and_an_independent_bot_action() -> Result<()> {
    with_uia(|u| {
        let pid = std::process::id() as i32;
        let selected = workbench::selected(u, pid)?;
        let active = Control {
            role: UIA_TabItemControlTypeId,
            selected: Some(true),
            ..OPEN
        };
        let inactive = Control {
            selected: Some(false),
            ..active
        };
        assert_eq!(
            find::query(&Node::root(NAV, &[inactive]), &selected)?,
            Match::Missing
        );
        assert_eq!(
            find::query(&Node::root(NAV, &[active]), &selected)?,
            Match::Unique(FIRST)
        );
        assert_eq!(
            find::query(&Node::root(NAV, &[active, active]), &selected)?,
            Match::Ambiguous
        );
        let action = unsafe {
            u.CreateAndCondition(&condition(u, 1, pid, false)?, &workbench::actionable(u)?)?
        };
        assert_eq!(
            find::query(&Node::root(TAB, &[BOT]), &action)?,
            Match::Missing
        );
        assert_eq!(
            find::query(
                &Node::root(
                    TAB,
                    &[Control {
                        invoke: true,
                        ..BOT
                    }]
                ),
                &action
            )?,
            Match::Unique(SECOND)
        );
        Ok(())
    })
}

#[test]
fn windows_uia_bot_label_and_container_are_independent() -> Result<()> {
    with_uia(|u| {
        let pid = std::process::id() as i32;
        let strict = condition(u, 1, pid, false)?;
        let expanded = condition(u, 1, pid, true)?;
        let icon = Control {
            role: UIA_ImageControlTypeId,
            help: BOT.name,
            name: "",
            ..BOT
        };
        let content = Control {
            role: UIA_PaneControlTypeId,
            ..TAB
        };
        let root = Node::root(content, &[icon]);
        assert_eq!(find::query(&root, &strict)?, Match::Missing);
        assert_eq!(find::query(&root, &expanded)?, Match::Unique(SECOND));
        let named =
            unsafe { u.CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(TAB.name))? };
        for (parent, eligible) in [(content, false), (TAB, true)] {
            let Match::Unique(rect) = find::query(&Node::root(parent, &[icon]), &named)? else {
                panic!("missing workbench")
            };
            assert_eq!(
                navigation_container(
                    1,
                    WINDOW,
                    96,
                    Geometry {
                        rect,
                        role: parent.role
                    },
                    true
                ),
                eligible
            );
        }
        // A null provider name is not positively empty. Never accept the alias.
        let absent = Control {
            null_name: true,
            ..icon
        };
        assert_eq!(
            find::query(&Node::root(TAB, &[absent]), &expanded)?,
            Match::Missing
        );
        let conflict = Control {
            name: OPEN.name,
            ..icon
        };
        assert_eq!(
            find::query(&Node::root(TAB, &[conflict]), &expanded)?,
            Match::Missing
        );
        let suffix = Control {
            name: "智能机器人 (F1)",
            ..BOT
        };
        assert_eq!(
            find::query(&Node::root(TAB, &[suffix]), &expanded)?,
            Match::Missing
        );
        Ok(())
    })
}
