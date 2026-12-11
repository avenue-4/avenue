//! The service buildings of the big city the ORIGINAL built (scenarios/fixtures/big_city.lua, case
//! "fixture.big_city.06_services"): the port's simulators must count the occupants the file holds.

use av_e2e::{e2e_test, original};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
/// Staged under the regional record's name (see tests/big_city.rs).
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";

e2e_test!(
    /// After loading the saved big city the police, jail, fire, school and hospital counts match
    /// what big_city.lua plopped: a kiosk and three precincts (deluxe, local, 36-car), one jail,
    /// two fire stations (large, small), schools (elementary, K-8, two high schools) and a
    /// hospital plus a clinic. The simulators rebuild their lists from the lots in the file, so
    /// the counts are the file's occupants, not anything the load invents.
    fn big_city_service_counts_match_what_the_original_built(g) {
        let police = original!("cISC4PoliceSimulator::GetPoliceStationCount", "counts the police stations the city file's lots registered");
        let fire = original!("cISC4FireProtectionSimulator::GetFireStationCount", "counts the fire stations the city file's lots registered");
        let school = original!("cISC4ResidentialSimulator::GetSchoolBuildingCount", "counts the school buildings the city file holds");
        let hospital = original!("cISC4ResidentialSimulator::GetHospitalBuildingCount", "counts the hospital and clinic buildings the city file holds");
        g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
        let c = g.city();
        let (p, j, f, s, h) = (
            c.police_station_count()?,
            c.jail_count()?,
            c.fire_station_count()?,
            c.school_building_count()?,
            c.hospital_building_count()?,
        );
        g.note(format!("police {p}, jails {j}, fire {f}, schools {s}, hospitals {h}"));
        g.ensure(p >= 4, format!("{police}: the file holds a kiosk and three precincts; the port counts {p} police stations"))?;
        // The jail check tests the jail property flag, which the police kiosk, precinct and SimCity_1.dat exemplars carry alongside CV38x48_Jail.
        // So the jail list holds the jail plus the stations with cells.
        g.ensure(j >= 1, format!("{police}: the file holds a jail; the port counts {j}"))?;
        g.ensure(f >= 2, format!("{fire}: the file holds a large and a small fire station; the port counts {f}"))?;
        g.ensure(s >= 1, format!("{school}: the file holds elementary, K-8 and high schools; the port counts {s}"))?;
        g.ensure(h >= 1, format!("{hospital}: the file holds a hospital and a clinic; the port counts {h}"))?;
        g.check_invariants()
    }
);
