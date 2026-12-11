//! A city founded through the establish dialog, saved with the keyboard: one file named after
//! the city, and a second save of the unchanged paused city is byte-identical.

use av_e2e::{e2e_test, original};

e2e_test!(
    /// Founding an empty tile as "Night" and pressing ctrl+s writes the city's own `.sc4` file, whose name carries the city name (neighbour tiles may be rewritten too); saving again without a frame between is byte-identical.
    /// The save path is built from the city's name and serial, so the file is named after the city and the same path is rewritten each time.
    fn founded_city_saves_one_file_named_after_it(g) {
        let save = original!(
            "cSC4App::SaveCity",
            "SaveCity writes the city's own path (SC4CreateSavePathForCity of its name and serial): one file, named after the city"
        );
        g.to_region("Timbuktu")?;
        g.enter_empty_tile_by_click()?;
        g.pause();
        g.found_city_by_ui("Night", "Mayor")?;
        g.ensure(g.established()?, "the city is not established after the dialog")?;
        let files = g.save_by_keys()?;
        // TODO(e2e): the port also rewrites the neighbour tiles' files (see tests/flow.rs); whether
        // the original's save does is not checked yet, so only the city's own file is asserted.
        let own = g.k.city_save_path().ok_or("the city has no save path after ctrl+s")?;
        g.ensure(files.contains(&own), format!("{save}: ctrl+s wrote {files:?}, not the city's own path {}", own.display()))?;
        let name = own.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        g.ensure(name.contains("Night"), format!("{save}: the saved file {name:?} is not named after the city"))?;
        g.check_second_save_identical()
    }
);
