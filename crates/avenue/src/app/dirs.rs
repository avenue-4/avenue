//! Directory and file-name state for the app: 18 string members, each with a getter.

use std::cell::RefCell;

use super::Application;

/// Each member is a string.
#[derive(Default)]
pub struct AppDirectories {
    /// Module file name, taken from the module's path; also the app name.
    pub app_name: RefCell<String>,
    /// The app directory; the CD app directory.
    pub app: RefCell<String>,
    pub cd_app: RefCell<String>,
    /// The data directory; the CD data directory.
    pub data: RefCell<String>,
    pub cd_data: RefCell<String>,
    /// The plugin directory; the CD plugin directory.
    pub plugin: RefCell<String>,
    pub cd_plugin: RefCell<String>,
    /// Set by `PreFrameWorkInit`; meaning from its writer.
    pub s1c8: RefCell<String>,
    /// Sku-specific.
    pub sku: RefCell<String>,
    /// The user data directory.
    pub user_data: RefCell<String>,
    /// Built lazily: user plugins, regions, `MySim`, albums, `HTTPCache`, temp, exception reports,
    /// test scripts.
    pub user_plugin: RefCell<String>,
    pub regions: RefCell<String>,
    pub my_sim: RefCell<String>,
    pub album: RefCell<String>,
    pub http_cache: RefCell<String>,
    pub temp: RefCell<String>,
    pub exception_reports: RefCell<String>,
    pub test_script: RefCell<String>,
}

impl Application {
    /// Sets up the directory paths: module path, app and data dirs from the bundle, user data dir, Plugins, and `Sku_Data`.
    /// The bundle part runs before preferences are read and the file-system part after system services are added (see `pre_init.rs`); this runs both, in that order.
    pub fn setup_directories(&self) {
        self.setup_directories_from_bundle();
        self.setup_directories_from_file_system();
    }

    /// The members (tests and the cards that fill them).
    pub fn directories(&self) -> &AppDirectories {
        &self.dirs
    }

    // The getters below return copies of the members. The lazily filled ones populate their member from the user data directory on first use.

    /// Returns the app name.
    pub fn get_app_name(&self) -> String {
        self.dirs.app_name.borrow().clone()
    }
    /// Returns the app directory.
    pub fn get_app_directory(&self) -> String {
        self.dirs.app.borrow().clone()
    }
    /// Returns the CD app directory.
    pub fn get_cd_app_directory(&self) -> String {
        self.dirs.cd_app.borrow().clone()
    }
    /// Returns the data directory. When `language >= 0`, the current language's directory name is appended, followed by "/".
    /// Index 0 selects the current language; the name string starts as "English".
    pub fn get_data_directory(&self, language: i32) -> String {
        let mut s = self.dirs.data.borrow().clone();
        if language >= 0 {
            s.push_str(&current_language_directory_name());
            s.push('/');
        }
        s
    }
    /// Returns the CD data directory; when `language >= 0`, the same language suffix is appended.
    pub fn get_cd_data_directory(&self, language: i32) -> String {
        let mut s = self.dirs.cd_data.borrow().clone();
        if language >= 0 {
            s.push_str(&current_language_directory_name());
            s.push('/');
        }
        s
    }
    /// Returns the plugin directory.
    pub fn get_plugin_directory(&self) -> String {
        self.dirs.plugin.borrow().clone()
    }
    /// Returns the CD plugin directory.
    pub fn get_cd_plugin_directory(&self) -> String {
        self.dirs.cd_plugin.borrow().clone()
    }
    /// Returns the SKU-specific directory.
    pub fn get_sku_specific_directory(&self) -> String {
        self.dirs.sku.borrow().clone()
    }
    /// Returns the user data directory.
    pub fn get_user_data_directory(&self) -> String {
        self.dirs.user_data.borrow().clone()
    }
    /// Returns the user plugin directory, filling it from the user data directory with "Plugins/" appended on first use.
    pub fn get_user_plugin_directory(&self) -> String {
        self.lazy_user_dir(&self.dirs.user_plugin, "Plugins")
    }
    /// Returns the regions directory, filling it from the user data directory with "Regions/" appended on first use.
    pub fn get_regions_directory(&self) -> String {
        self.lazy_user_dir(&self.dirs.regions, "Regions")
    }
    /// Returns the `MySim` directory, filling it from the user data directory with "`MySim`/" appended on first use.
    pub fn get_my_sim_directory(&self) -> String {
        self.lazy_user_dir(&self.dirs.my_sim, "MySim")
    }
    /// Returns the albums directory, filling it from the user data directory with "Albums/" appended on first use.
    pub fn get_album_directory(&self) -> String {
        self.lazy_user_dir(&self.dirs.album, "Albums")
    }
    /// Returns the HTTP cache directory, filling it from the user data directory with "`HTTPCache`/" appended on first use.
    pub fn get_http_cache_directory(&self) -> String {
        self.lazy_user_dir(&self.dirs.http_cache, "HTTPCache")
    }
    /// Fixes the HTTP cache directory for a test, so AddSystemServices does not create the user's.
    /// Unlike the original game, the HTTP cache directory can be set here.
    #[doc(hidden)]
    pub fn set_http_cache_directory_for_test(&self, dir: &str) {
        *self.dirs.http_cache.borrow_mut() = dir.to_string();
    }
    /// Returns the temp directory, filling it from the user data directory with "Temp/" appended on first use.
    pub fn get_temp_directory(&self) -> String {
        self.lazy_user_dir(&self.dirs.temp, "Temp")
    }
    /// Returns the exception reports directory, filling it from the user data directory with "Exception Reports/" appended on first use.
    pub fn get_exception_reports_directory(&self) -> String {
        self.lazy_user_dir(&self.dirs.exception_reports, "Exception Reports")
    }
    /// Returns the test script directory, filling it on first use from the data directory (without a language suffix) with "Scripts/" and "`TestScripts`/" appended.
    pub fn get_test_script_directory(&self) -> String {
        if self.dirs.test_script.borrow().is_empty() {
            // Built before borrowing mutably: the data directory getter takes its own borrows.
            let s = format!("{}Scripts/TestScripts/", self.get_data_directory(-1));
            *self.dirs.test_script.borrow_mut() = s;
        }
        self.dirs.test_script.borrow().clone()
    }
    /// Returns the app INI file name: "`SimCity` 4.ini" when the app name is empty, otherwise the app name plus ".ini".
    pub fn get_app_ini_file_name(&self) -> String {
        let name = self.dirs.app_name.borrow();
        if name.is_empty() { "SimCity 4.ini".to_string() } else { format!("{name}.ini") }
    }
    /// Returns the full path to the app INI file: the app directory plus the INI name if that file exists, otherwise the user data directory plus the INI name.
    pub fn get_app_ini_file_path(&self) -> String {
        let name = self.get_app_ini_file_name();
        let in_app = format!("{}{}", self.dirs.app.borrow(), name);
        if std::path::Path::new(&in_app).is_file() {
            in_app
        } else {
            format!("{}{}", self.dirs.user_data.borrow(), name)
        }
    }
    /// Returns the preferences file name: "`SimCity` 4.cfg" when the app name is empty, otherwise the app name plus ".cfg".
    pub fn get_app_preferences_file_name(&self) -> String {
        let name = self.dirs.app_name.borrow();
        if name.is_empty() { "SimCity 4.cfg".to_string() } else { format!("{name}.cfg") }
    }
    /// Returns the preferences file path: the user data directory plus the preferences file name.
    pub fn get_app_preferences_file_path(&self) -> String {
        format!("{}{}", self.dirs.user_data.borrow(), self.get_app_preferences_file_name())
    }

    fn lazy_user_dir(&self, member: &RefCell<String>, leaf: &str) -> String {
        // The user data directory is read (and its borrow released) before `member` is borrowed mutably.
        let user = self.get_user_data_directory();
        let mut m = member.borrow_mut();
        if m.is_empty() {
            *m = format!("{user}{leaf}/");
        }
        m.clone()
    }
}

/// `LM()->GetLanguageDirectoryName(s, 0)` with the "English" default the
/// getters set before the call (when there is no language manager the
/// default stays).
pub(crate) fn current_language_directory_name() -> String {
    av_iface::prelude::ctx()
        .try_language_manager()
        .and_then(|lm| lm.borrow().get_language_directory_name(0).map(str::to_string))
        .unwrap_or_else(|| "English".to_string())
}
