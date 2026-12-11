//! Creation order on loading Kensington (London), against two runs of the original
//! (`scenarios/evidence/original-tie/`): the order in which the load creates the lots and the
//! advices. Ties in the tract developer's lot sets and in each advisor's current-advice map follow
//! that order (B0490, B0486), so the port must create the loaded objects in the original's order.

use std::collections::BTreeMap;

use av_e2e::{Game, e2e_test};

const EVIDENCE: &str = "scenarios/evidence/original-tie/kensington-k0.txt";

/// The original's records: lots in creation order as `(x, z, size x, size z, configuration id)`,
/// and advices in creation order as `(advisor, guid)`.
type Lots = Vec<(i32, i32, i32, i32, u32)>;
type Advices = Vec<(i32, u32)>;

fn evidence() -> Result<(Lots, Advices), String> {
    let root = std::env::var_os("CARGO_MANIFEST_DIR")
        .map(std::path::PathBuf::from)
        .and_then(|m| m.ancestors().nth(2).map(std::path::Path::to_path_buf))
        .ok_or("CARGO_MANIFEST_DIR is not set")?;
    let text = std::fs::read_to_string(root.join(EVIDENCE)).map_err(|e| format!("{EVIDENCE}: {e}"))?;
    let (mut lots, mut advices) = (Vec::new(), Vec::new());
    for line in text.lines() {
        let w: Vec<&str> = line.split_whitespace().collect();
        let int = |i: usize| w.get(i).and_then(|s| s.parse::<i32>().ok()).ok_or(format!("bad line: {line}"));
        let hex = |i: usize| w.get(i).and_then(|s| u32::from_str_radix(s, 16).ok()).ok_or(format!("bad line: {line}"));
        match w.first() {
            Some(&"lot") => lots.push((int(2)?, int(3)?, int(4)?, int(5)?, hex(6)?)),
            Some(&"adv") => advices.push((int(1)?, hex(2)?)),
            _ => {}
        }
    }
    Ok((lots, advices))
}

/// Compares two lists of the same items in creation order: the original's must all be in the
/// port's, in the same order. Returns how many items the port shares with the original.
fn same_order<T: PartialEq + std::fmt::Debug>(port: &[T], original: &[T]) -> Result<usize, String> {
    let both_p: Vec<&T> = port.iter().filter(|x| original.contains(x)).collect();
    let both_o: Vec<&T> = original.iter().filter(|x| port.contains(x)).collect();
    if let Some(k) = both_p.iter().zip(&both_o).position(|(a, b)| a != b) {
        return Err(format!(
            "{} common items, first difference at {k}: port {:?}, original {:?}",
            both_p.len(),
            both_p[k],
            both_o[k]
        ));
    }
    if both_o.len() != original.len() {
        let missing = original.iter().find(|x| !port.contains(x));
        return Err(format!(
            "the port has {} of the original's {} items (first missing: {missing:?})",
            both_o.len(),
            original.len()
        ));
    }
    Ok(both_o.len())
}

fn open_kensington(g: &Game) -> Result<(), String> {
    g.load_city_from_data("London", "City - Kensington.sc4", "Kensington")
}

e2e_test!(
    /// Behaviour: loading Kensington creates its lots and its advices in the original's order.
    /// Why: two runs of the original on the same load list the 2335 lots in the same address order
    /// and the 2814 advices with the same session IDs (a counter the advice constructor increments);
    /// the original's lot sets and advice ties are ordered by pointer, which in those runs is
    /// creation order.
    fn kensington_loads_lots_and_advices_in_the_originals_order(g) {
        let (want_lots, want_advices) = evidence()?;
        open_kensington(g)?;
        let city = g.city().raw()?;
        let lm = g.city().get("lot manager", |c| c.get_lot_manager())?;
        let mut raw = Vec::new();
        lm.get_lots_in_cell_rect(&mut raw, 0, 0, city.cell_count_x() - 1, city.cell_count_z() - 1, false);
        let mut seen = std::collections::BTreeSet::new();
        let mut lots: Vec<(u64, (i32, i32, i32, i32, u32))> = Vec::new();
        for l in &raw {
            if !seen.insert(std::rc::Rc::as_ptr(l).cast::<()>() as usize) {
                continue;
            }
            let (mut x, mut z, mut sx, mut sz) = (0, 0, 0u8, 0u8);
            l.get_location(&mut x, &mut z);
            l.get_size(&mut sx, &mut sz);
            let id = l.get_lot_configuration().map_or(0, |c| c.get_id().cast_unsigned());
            lots.push((l.creation_serial(), (x, z, i32::from(sx), i32::from(sz), id)));
        }
        lots.sort_by_key(|l| l.0);
        let lots: Lots = lots.into_iter().map(|l| l.1).collect();
        let sys = g.city().get("advisor system", |c| c.get_advisor_system())?;
        let mut by_advisor: BTreeMap<i32, Vec<u32>> = BTreeMap::new();
        for &(adv, guid) in &want_advices {
            by_advisor.entry(adv).or_default().push(guid);
        }
        let mut advices: Vec<(u32, (i32, u32))> = Vec::new();
        for (&adv, guids) in &by_advisor {
            let Some(a) = sys.get_advisor(adv) else { continue };
            for &guid in guids {
                if let Some(x) = a.get_advice_by_guid(guid.cast_signed()) {
                    advices.push((x.get_session_id().cast_unsigned(), (adv, guid)));
                }
            }
        }
        advices.sort_by_key(|a| a.0);
        let advices: Advices = advices.into_iter().map(|a| a.1).collect();
        g.note(format!(
            "port: {} lots, {} of the original's {} advices; original: {} lots",
            lots.len(),
            advices.len(),
            want_advices.len(),
            want_lots.len()
        ));
        let mut errors = Vec::new();
        if let Err(d) = same_order(&lots, &want_lots) {
            errors.push(format!("lot creation order: {d}"));
        }
        if let Err(d) = same_order(&advices, &want_advices) {
            errors.push(format!("advice creation order: {d}"));
        }
        g.ensure(errors.is_empty(), errors.join("; "))
    }
);
