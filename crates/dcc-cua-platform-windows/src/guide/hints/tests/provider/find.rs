//! Translate the actual UIA COM predicate to the C ABI understood by UiaFind.
//! UIAutomationCore evaluates it on the windowless fragment. There is no
//! desktop root and no test-side evaluator for property comparisons.
use super::*;
use std::{mem::ManuallyDrop, ptr::null_mut};
use windows::Win32::System::{
    Com::{CoTaskMemFree, SAFEARRAY},
    Ole::*,
    Variant::{VT_VARIANT, VariantToDoubleArray},
};
use windows::core::Interface;

enum Filter {
    Property(UiaPropertyCondition),
    Group {
        node: UiaAndOrCondition,
        _children: Vec<Filter>,
        _links: Vec<*mut UiaCondition>,
    },
}
impl Drop for Filter {
    fn drop(&mut self) {
        if let Self::Property(p) = self {
            // SAFETY: PropertyValue transfers one owned VARIANT.
            unsafe { ManuallyDrop::drop(&mut p.Value) }
        }
    }
}
impl Filter {
    fn ptr(&mut self) -> *mut UiaCondition {
        match self {
            Self::Property(p) => std::ptr::from_mut(p).cast(),
            Self::Group { node, .. } => std::ptr::from_mut(node).cast(),
        }
    }

    fn from_com(c: &IUIAutomationCondition) -> Result<Self> {
        // SAFETY: all interfaces and their arrays stay in this COM apartment.
        // Move the returned references out before freeing the COM task buffer.
        unsafe {
            if let Ok(p) = c.cast::<IUIAutomationPropertyCondition>() {
                return Ok(Self::Property(UiaPropertyCondition {
                    ConditionType: ConditionType_Property,
                    PropertyId: p.PropertyId()?,
                    Flags: p.PropertyConditionFlags()?,
                    Value: ManuallyDrop::new(p.PropertyValue()?),
                }));
            }
            let mut values = null_mut();
            let mut len = 0;
            let kind = if let Ok(and) = c.cast::<IUIAutomationAndCondition>() {
                and.GetChildrenAsNativeArray(&mut values, &mut len)?;
                ConditionType_And
            } else {
                c.cast::<IUIAutomationOrCondition>()?
                    .GetChildrenAsNativeArray(&mut values, &mut len)?;
                ConditionType_Or
            };
            assert!(len > 0 && !values.is_null());
            let conditions: Vec<_> = std::slice::from_raw_parts_mut(values, len as usize)
                .iter_mut()
                .map(Option::take)
                .collect();
            CoTaskMemFree(Some(values.cast()));
            let mut children = conditions
                .into_iter()
                .map(|item| Self::from_com(&item.unwrap()))
                .collect::<Result<Vec<_>>>()?;
            // Neither backing allocation is modified while native pointers are live.
            let mut links = children.iter_mut().map(Self::ptr).collect::<Vec<_>>();
            let node = UiaAndOrCondition {
                ConditionType: kind,
                ppConditions: links.as_mut_ptr(),
                cConditions: len,
            };
            Ok(Self::Group {
                node,
                _children: children,
                _links: links,
            })
        }
    }
}

#[derive(Default)]
struct Array(*mut SAFEARRAY);
impl Drop for Array {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = SafeArrayDestroy(self.0);
            }
        }
    }
}

pub(super) fn query(
    root: &IRawElementProviderSimple,
    condition: &IUIAutomationCondition,
) -> Result<Match> {
    let mut filter = Filter::from_com(condition)?;
    let mut find = UiaFindParams {
        MaxDepth: 3,
        FindFirst: false.into(),
        ExcludeRoot: true.into(),
        pFindCondition: filter.ptr(),
    };
    let mut props = [UIA_BoundingRectanglePropertyId.0];
    let mut view = UiaCondition {
        ConditionType: ConditionType_True,
    };
    let mut cache = UiaCacheRequest {
        pViewCondition: &mut view,
        Scope: TreeScope_Element,
        pProperties: props.as_mut_ptr(),
        cProperties: 1,
        automationElementMode: AutomationElementMode_None,
        ..Default::default()
    };
    let (mut data, mut offsets, mut trees) = (Array::default(), Array::default(), Array::default());
    // SAFETY: UiaFind borrows the filter, explicitly scoped provider and cache.
    // The node and all three independent result arrays have a single owner.
    unsafe {
        let mut node = HUIANODE::default();
        UiaNodeFromProvider(root, &mut node)?;
        assert!(!node.is_invalid());
        let result = UiaFind(
            node,
            &mut find,
            &mut cache,
            &mut data.0,
            &mut offsets.0,
            &mut trees.0,
        );
        UiaNodeRelease(node).ok()?;
        result?;
        let count = if offsets.0.is_null() {
            0
        } else {
            SafeArrayGetUBound(offsets.0, 1)? + 1
        };
        Ok(classify(count, WINDOW, || {
            assert!(!data.0.is_null());
            assert_eq!(SafeArrayGetDim(data.0), 2);
            assert_eq!(
                SafeArrayGetElemsize(data.0) as usize,
                std::mem::size_of::<VARIANT>()
            );
            assert_eq!(SafeArrayGetVartype(data.0).unwrap(), VT_VARIANT);
            let mut value = VARIANT::default();
            // The first cache column is reserved for the UIA node.
            SafeArrayGetElement(
                data.0,
                [0i32, 1].as_ptr(),
                std::ptr::from_mut(&mut value).cast(),
            )
            .unwrap();
            let mut bounds = [0.; 4];
            let mut n = 0;
            VariantToDoubleArray(&value, &mut bounds, &mut n).unwrap();
            assert_eq!(n, 4);
            let [left, top, w, h] = bounds.map(|x| x as i32);
            Some(RECT {
                left,
                top,
                right: left + w,
                bottom: top + h,
            })
        }))
    }
}
