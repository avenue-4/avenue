// Generated test double for the `DepartmentBudgetInterface` interface. It records each call to a log and returns configured values.
// Usage: `let f = FakeDepartmentBudgetInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_departmentbudget; struct FakeDepartmentBudgetInterface: dyn av_iface::DepartmentBudgetInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "GetDepartmentID", "GetDepartmentName", "SetDepartmentName", "GetBudgetGroup", "SetBudgetGroup", "GetIsFixedFunding", "SetFixedFunding", "GetFundingPercentage", "SetFundingPercentage", "GetMaxAllowedFundingPercentage", "SetMaxAllowedFundingPercentage", "GetIdealMonthlyFunding", "GetTotalExpenses", "GetTotalIncome", "CreateLineItem", "CreateLineItemForBuildingType", "RemoveLineItem", "GetLineItem", "GetAllLineItems", "AddLocallyFundedObject", "RemoveLocallyFundedObject", "SetLocalFundingPercent", "SetLocalFullFunding", "GetLocalFundingPercent", "GetLocalFullFunding", "IsLocallyFundedObjectInDepartment", "RecalculateAllLineItemCurrentExpenses", "GetTotalSpending", "SetTotalSpending", "GetLocallyFundedItemsByPurpose", "HasLocallyFundedItemsByPurpose", "Dtor", "DeletingDtor", "Write", "Read", "GetGZCLSID"];
    iid Some(0x223e2b67);
    impl av_iface::DepartmentBudgetInterface {
        3 fn get_department_id() -> i32 [] |v| v.int() as i32;
        4 fn get_department_name(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        5 fn set_department_name(p0: u32, p1: u32) [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4)];
        6 fn get_budget_group() -> i32 [] |v| v.int() as i32;
        7 fn set_budget_group(p0: u32) [Arg::Int(u64::from(p0), 4)];
        8 fn get_is_fixed_funding() -> bool [] |v| v.int() as u8 != 0;
        9 fn set_fixed_funding(p0: bool) [Arg::Bool(p0)];
        10 fn get_funding_percentage() -> Percentage [] |v| Percentage(v.int() as f32);
        11 fn set_funding_percentage(p0: &Percentage, p1: u32) [Arg::Ref(crate::fakes::addr(p0), p0), Arg::Int(u64::from(p1), 4)];
        12 fn get_max_allowed_funding_percentage() -> Percentage [] |v| Percentage(v.int() as f32);
        13 fn set_max_allowed_funding_percentage(p0: &Percentage) [Arg::Ref(crate::fakes::addr(p0), p0)];
        14 fn get_ideal_monthly_funding() -> i64 [] |v| v.int() as i64;
        15 fn get_total_expenses() -> i64 [] |v| v.int() as i64;
        16 fn get_total_income() -> i64 [] |v| v.int() as i64;
        17 fn create_line_item(p0: u32, p1: bool) -> Option<Rc<dyn LineItemInterface>> [Arg::Int(u64::from(p0), 4), Arg::Bool(p1)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn LineItemInterface>>::new(v)).value();
        18 fn create_line_item_for_building_type(p0: u32, p1: bool) -> Option<Rc<dyn LineItemInterface>> [Arg::Int(u64::from(p0), 4), Arg::Bool(p1)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn LineItemInterface>>::new(v)).value();
        19 fn remove_line_item(p0: u32) [Arg::Int(u64::from(p0), 4)];
        20 fn get_line_item(p0: u32) -> Option<Rc<dyn LineItemInterface>> [Arg::Int(u64::from(p0), 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn LineItemInterface>>::new(v)).value();
        21 fn get_all_line_items(p0: &mut Vec<Rc<dyn LineItemInterface>>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        22 fn add_locally_funded_object(p0: Option<&Rc<dyn PropertyHolderInterface>>, p1: u32) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(u64::from(p1), 4)];
        23 fn remove_locally_funded_object(p0: Option<&Rc<dyn PropertyHolderInterface>>, p1: u32) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(u64::from(p1), 4)];
        24 fn set_local_funding_percent(p0: Option<&Rc<dyn PropertyHolderInterface>>, p1: &Percentage, p2: u32) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Ref(crate::fakes::addr(p1), p1), Arg::Int(u64::from(p2), 4)];
        25 fn set_local_full_funding(p0: Option<&Rc<dyn PropertyHolderInterface>>, p1: i64, p2: u32) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(p1 as u64, 8), Arg::Int(u64::from(p2), 4)];
        26 fn get_local_funding_percent(p0: Option<&Rc<dyn PropertyHolderInterface>>, p1: u32) -> Percentage [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(u64::from(p1), 4)] |v| Percentage(v.int() as f32);
        27 fn get_local_full_funding(p0: Option<&Rc<dyn PropertyHolderInterface>>, p1: u32) -> i64 [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(u64::from(p1), 4)] |v| v.int() as i64;
        28 fn is_locally_funded_object_in_department(p0: Option<&Rc<dyn PropertyHolderInterface>>, p1: u32) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(u64::from(p1), 4)] |v| v.int() as u8 != 0;
        29 fn recalculate_all_line_item_current_expenses() [];
        30 fn get_total_spending() -> i64 [] |v| v.int() as i64;
        31 fn set_total_spending(p0: i64) [Arg::Int(p0 as u64, 8)];
        32 fn get_locally_funded_items_by_purpose(p0: u32, p1: &mut Vec<Rc<dyn PropertyHolderInterface>>) [Arg::Int(u64::from(p0), 4), Arg::Mut(crate::fakes::addr(&*p1), p1)];
        33 fn has_locally_funded_items_by_purpose(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
    }
}
