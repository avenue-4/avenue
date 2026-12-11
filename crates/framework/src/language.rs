use crate::cast::*;
use std::collections::BTreeSet;

pub const LANGUAGE_MANAGER_IID: u32 = 5552085;
pub const LANGUAGE_SERVICE_ID: u32 = 1142837360;
pub const LANGUAGE_SERVICE_PRIORITY: i32 = -3000000;
pub const SYSTEM_SERVICE_IID: u32 = 679458455;

pub const MIN_LANGUAGE_ID: u32 = 1;
pub const MAX_LANGUAGE_ID: u32 = 44;

/// Language IDs matching the original LanguageManager.
/// Values 1..=44 are valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u32)]
pub enum Language {
    English = 1,
    UKEnglish = 2,
    French = 3,
    German = 4,
    Italian = 5,
    Spanish = 6,
    Dutch = 7,
    Danish = 8,
    Swedish = 9,
    Norwegian = 10,
    Finnish = 11,
    Hebrew = 12,
    Russian = 13,
    Portuguese = 14,
    Japanese = 15,
    Polish = 16,
    SimplifiedChinese = 17,
    TraditionalChinese = 18,
    Thai = 19,
    Korean = 20,
    Hindi = 21,
    Arabic = 22,
    Bulgarian = 23,
    Cyrillic = 24,
    Ukrainian = 25,
    Czech = 26,
    Greek = 27,
    Hungarian = 28,
    Icelandic = 29,
    Romanian = 30,
    Latin = 31,
    Slovak = 32,
    Albanian = 33,
    Turkish = 34,
    BrazilianPortuguese = 35,
    SwissFrench = 36,
    CanadianFrench = 37,
    BelgianFrench = 38,
    SwissGerman = 39,
    SwissItalian = 40,
    BelgianDutch = 41,
    MexicanSpanish = 42,
    Tagalog = 43,
    Vietnamese = 44,
}

impl Language {
    pub fn from_id(id: u32) -> Option<Language> {
        Some(match id {
            1 => Language::English,
            2 => Language::UKEnglish,
            3 => Language::French,
            4 => Language::German,
            5 => Language::Italian,
            6 => Language::Spanish,
            7 => Language::Dutch,
            8 => Language::Danish,
            9 => Language::Swedish,
            10 => Language::Norwegian,
            11 => Language::Finnish,
            12 => Language::Hebrew,
            13 => Language::Russian,
            14 => Language::Portuguese,
            15 => Language::Japanese,
            16 => Language::Polish,
            17 => Language::SimplifiedChinese,
            18 => Language::TraditionalChinese,
            19 => Language::Thai,
            20 => Language::Korean,
            21 => Language::Hindi,
            22 => Language::Arabic,
            23 => Language::Bulgarian,
            24 => Language::Cyrillic,
            25 => Language::Ukrainian,
            26 => Language::Czech,
            27 => Language::Greek,
            28 => Language::Hungarian,
            29 => Language::Icelandic,
            30 => Language::Romanian,
            31 => Language::Latin,
            32 => Language::Slovak,
            33 => Language::Albanian,
            34 => Language::Turkish,
            35 => Language::BrazilianPortuguese,
            36 => Language::SwissFrench,
            37 => Language::CanadianFrench,
            38 => Language::BelgianFrench,
            39 => Language::SwissGerman,
            40 => Language::SwissItalian,
            41 => Language::BelgianDutch,
            42 => Language::MexicanSpanish,
            43 => Language::Tagalog,
            44 => Language::Vietnamese,
            _ => return None,
        })
    }

    pub fn id(self) -> u32 {
        self as u32
    }

    pub fn english_name(self) -> &'static str {
        match self {
            Language::English => "English",
            Language::UKEnglish => "UK English",
            Language::French => "French",
            Language::German => "German",
            Language::Italian => "Italian",
            Language::Spanish => "Spanish",
            Language::Dutch => "Dutch",
            Language::Danish => "Danish",
            Language::Swedish => "Swedish",
            Language::Norwegian => "Norwegian",
            Language::Finnish => "Finnish",
            Language::Hebrew => "Hebrew",
            Language::Russian => "Russian",
            Language::Portuguese => "Portuguese",
            Language::Japanese => "Japanese",
            Language::Polish => "Polish",
            Language::SimplifiedChinese => "Simplified Chinese",
            Language::TraditionalChinese => "Traditional Chinese",
            Language::Thai => "Thai",
            Language::Korean => "Korean",
            Language::Hindi => "Hindi",
            Language::Arabic => "Arabic",
            Language::Bulgarian => "Bulgarian",
            Language::Cyrillic => "Cyrillic",
            Language::Ukrainian => "Ukranian",
            Language::Czech => "Czech",
            Language::Greek => "Greek",
            Language::Hungarian => "Hungarian",
            Language::Icelandic => "Icelandic",
            Language::Romanian => "Romanian",
            Language::Latin => "Latin",
            Language::Slovak => "Slovak",
            Language::Albanian => "Albanian",
            Language::Turkish => "Turkish",
            Language::BrazilianPortuguese => "Brazilian Portuguese",
            Language::SwissFrench => "Swiss French",
            Language::CanadianFrench => "Canadian French",
            Language::BelgianFrench => "Belgian French",
            Language::SwissGerman => "Swiss German",
            Language::SwissItalian => "Swiss Italian",
            Language::BelgianDutch => "Belgian Dutch",
            Language::MexicanSpanish => "Mexican Spanish",
            Language::Tagalog => "Tagalog",
            Language::Vietnamese => "Vietnamese",
        }
    }

    pub fn local_name(self) -> &'static str {
        match self {
            Language::English | Language::UKEnglish => "English",
            Language::French => "Fran\u{00e7}ais",
            Language::German => "Deutsch",
            Language::Italian => "Italiano",
            Language::Spanish => "Espa\u{00f1}ol",
            Language::Dutch => "Nederlands",
            Language::Danish => "Dansk",
            Language::Swedish => "Svensk",
            Language::Finnish => "Suomi",
            Language::Portuguese | Language::BrazilianPortuguese => "Portugues",
            _ => "Untranslated",
        }
    }

    /// 8-char directory name used for localized resource folders.
    /// Original: `GetLanguageDirectoryName` — most use english name, some are abbreviated.
    pub fn directory_name(self) -> &'static str {
        match self {
            Language::UKEnglish => "UKEnglsh",
            Language::Norwegian => "Norwgian",
            Language::Portuguese => "Portuges",
            Language::SimplifiedChinese => "SChinese",
            Language::TraditionalChinese => "TChinese",
            Language::Bulgarian => "Blgarian",
            Language::Hungarian => "Hngarian",
            Language::Icelandic => "Icelandc",
            Language::BrazilianPortuguese => "Portgese",
            Language::SwissFrench => "SFrench",
            Language::CanadianFrench => "CFrench",
            Language::BelgianFrench => "BFrench",
            Language::SwissGerman => "SGerman",
            Language::SwissItalian => "SItalian",
            Language::BelgianDutch => "BDutch",
            Language::MexicanSpanish => "MSpanish",
            Language::Vietnamese => "Vietnmse",
            other => other.english_name(),
        }
    }

    /// ISO 639 language code. Original: `GetISO639LanguageCodeFromLanguageID`.
    pub fn iso639_code(self) -> &'static str {
        match self {
            Language::English | Language::UKEnglish => "en",
            Language::French | Language::SwissFrench | Language::CanadianFrench | Language::BelgianFrench => "fr",
            Language::German | Language::SwissGerman => "de",
            Language::Italian | Language::SwissItalian => "it",
            Language::Spanish | Language::MexicanSpanish => "es",
            Language::Dutch | Language::BelgianDutch => "nl",
            Language::Danish => "da",
            Language::Swedish => "sv",
            Language::Norwegian => "no",
            Language::Finnish => "fi",
            Language::Hebrew => "he",
            Language::Russian | Language::Cyrillic => "ru",
            Language::Portuguese | Language::BrazilianPortuguese => "pt",
            Language::Japanese => "ja",
            Language::Polish => "pl",
            Language::SimplifiedChinese | Language::TraditionalChinese => "zh",
            Language::Thai => "th",
            Language::Korean => "ko",
            Language::Hindi => "hi",
            Language::Arabic => "ar",
            Language::Bulgarian => "bg",
            Language::Ukrainian => "uk",
            Language::Czech => "cs",
            Language::Greek => "el",
            Language::Hungarian => "hu",
            Language::Icelandic => "is",
            Language::Romanian => "ro",
            Language::Latin => "la",
            Language::Slovak => "sk",
            Language::Albanian => "sq",
            Language::Turkish => "tr",
            Language::Tagalog => "tl",
            Language::Vietnamese => "vi",
        }
    }
}

/// System service for internationalisation, managing the current language and country.
/// `ServiceID`: 1142837360, Priority: -3000000
pub struct LanguageManager {
    current_language: u32,
    /// Current country id, 54 by default. The constructor also sets the current language to 1.
    current_country: u32,
    available_languages: BTreeSet<u32>,
}

impl LanguageManager {
    pub fn new() -> Self {
        Self { current_language: 1, current_country: 54, available_languages: BTreeSet::new() }
    }

    pub fn get_current_language(&self) -> u32 {
        self.current_language
    }

    /// Switches to language `id`; 0 selects language 1. If `id` is already the current language, returns true at once. A language that `CanSwitchToLanguage` refuses returns false. Otherwise the id is stored in the manager and in the language utility, which reads it back. The runtime library name is then looked up: if there is none, returns false (the language stays switched). Otherwise true is returned. The process-wide C locale is never changed.
    pub fn set_current_language(&mut self, id: u32) -> bool {
        let id = if id == 0 { 1 } else { id };
        if id == self.current_language {
            return true;
        }
        if !self.can_switch_to_language(id) {
            return false;
        }
        self.current_language = id;
        let Some(name) = self.get_language_runtime_library_name(id) else {
            return false;
        };
        // The process-wide C locale is deliberately left untouched: changing it would switch
        // decimal separators to commas for non-English languages.
        let _ = name;
        true
    }

    /// Runtime library name for language `id`; 0 means the current language. The name comes from the ISO 639 code for the id.
    pub fn get_language_runtime_library_name(&self, id: u32) -> Option<&'static str> {
        let id = if id == 0 { self.current_language } else { id };
        self.get_iso639_language_code_from_language_id(id)
    }

    /// ISO 639 language code for a language id; 0 means the current language. Codes: 2 and 25 are "uk", 12 "iw", 33 "al", 39 "gr", 42 "sp". An id outside the table sets "" and returns false (`None`).
    pub fn get_iso639_language_code_from_language_id(&self, id: u32) -> Option<&'static str> {
        let id = if id == 0 { self.current_language } else { id };
        Some(match id {
            3 | 36 | 37 | 38 => "fr",
            2 | 25 => "uk",
            5 | 40 => "it",
            7 | 41 => "nl",
            13 | 24 => "ru",
            17 | 18 => "zh",
            14 | 35 => "pt",
            1 => "en",
            4 => "de",
            6 => "es",
            8 => "da",
            9 => "sv",
            10 => "no",
            11 => "fi",
            12 => "iw",
            15 => "ja",
            16 => "pl",
            19 => "th",
            20 => "ko",
            21 => "hi",
            22 => "ar",
            23 => "bg",
            26 => "cs",
            27 => "el",
            28 => "hu",
            29 => "is",
            30 => "ro",
            31 => "la",
            32 => "sk",
            33 => "al",
            34 => "tr",
            39 => "gr",
            42 => "sp",
            43 => "tl",
            44 => "vi",
            _ => return None,
        })
    }

    /// Returns the current country id.
    pub fn get_current_country(&self) -> u32 {
        self.current_country
    }

    /// Sets the current country; 0 becomes 54. The id is stored as the current country (the language utility keeps its own copy, not modelled here). Always returns true.
    pub fn set_current_country(&mut self, id: u32) -> bool {
        self.current_country = if id != 0 { id } else { 54 };
        true
    }

    pub fn get_current_system_language(&self) -> u32 {
        1
    }

    pub fn add_available_language(&mut self, id: u32) {
        if (MIN_LANGUAGE_ID..=MAX_LANGUAGE_ID).contains(&id) {
            self.available_languages.insert(id);
        }
    }

    pub fn remove_available_language(&mut self, id: u32) -> bool {
        self.available_languages.remove(&id)
    }

    pub fn can_switch_to_language(&self, id: u32) -> bool {
        if self.available_languages.is_empty() {
            return true;
        }
        self.available_languages.contains(&id)
    }

    pub fn get_next_available_language(&self, current: &mut u32) -> bool {
        loop {
            *current += 1;
            if *current > MAX_LANGUAGE_ID {
                return false;
            }
            if self.can_switch_to_language(*current) {
                return true;
            }
        }
    }

    pub fn get_language_english_name(&self, id: u32) -> Option<&'static str> {
        let id = if id == 0 { self.current_language } else { id };
        Language::from_id(id).map(Language::english_name)
    }

    pub fn get_language_local_name(&self, id: u32) -> Option<&'static str> {
        let id = if id == 0 { self.current_language } else { id };
        Language::from_id(id).map(Language::local_name)
    }

    pub fn get_language_directory_name(&self, id: u32) -> Option<&'static str> {
        let id = if id == 0 { self.current_language } else { id };
        Language::from_id(id).map(Language::directory_name)
    }

    /// The language with this English name, compared without regard to ASCII case or spaces
    /// (`UKEnglish` names "UK English").
    pub fn get_language_id_from_english_name(&self, name: &str) -> Option<u32> {
        fn folded(s: &str) -> impl Iterator<Item = u8> + '_ {
            s.bytes().filter(|&b| b != b' ').map(|b| b.to_ascii_lowercase())
        }
        for id in MIN_LANGUAGE_ID..=MAX_LANGUAGE_ID {
            if let Some(lang) = Language::from_id(id)
                && folded(lang.english_name()).eq(folded(name))
            {
                return Some(id);
            }
        }
        None
    }

    pub fn get_language_id_from_local_name(&self, name: &str) -> Option<u32> {
        for id in MIN_LANGUAGE_ID..=MAX_LANGUAGE_ID {
            if let Some(lang) = Language::from_id(id)
                && lang.local_name().eq_ignore_ascii_case(name)
            {
                return Some(id);
            }
        }
        None
    }

    pub fn get_available_languages(&self) -> Vec<u32> {
        if self.available_languages.is_empty() {
            (MIN_LANGUAGE_ID..=MAX_LANGUAGE_ID).collect()
        } else {
            self.available_languages.iter().copied().collect()
        }
    }

    pub fn available_language_count(&self) -> usize {
        if self.available_languages.is_empty() { MAX_LANGUAGE_ID as usize } else { self.available_languages.len() }
    }
}

impl Default for LanguageManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Mapping from system language indices to internal language IDs.
/// Original: static const int table at `d_100a15eb0` (56 entries).
pub const SYSTEM_TO_LANGUAGE: [u32; 56] = [
    6, 2, 4, 38, 35, 23, 1, 6, 17, 6, 6, 26, 8, 1, 11, 0, 13, 4, 27, 0, 18, 28, 29, 1, 22, 22, 2, 12, 5, 15, 20, 42, 7,
    2, 10, 43, 16, 14, 30, 13, 17, 32, 1, 6, 9, 2, 1, 18, 19, 0, 25, 2, 1, 44, 32, 0,
];

/// Reverse mapping: internal language ID to system language index.
/// Original: static const int table at `d_100a15f90` (43 entries).
pub const LANGUAGE_TO_SYSTEM: [u32; 43] = [
    53, 17, 19, 30, 45, 34, 14, 46, 36, 16, 29, 41, 39, 31, 38, 10, 22, 50, 32, 25, 26, 7, 41, 52, 13, 20, 23, 24, 40,
    30, 43, 1, 51, 6, 47, 8, 5, 47, 47, 5, 33, 37, 55,
];

/// Language utility, modelling only the fields the methods here read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LanguageUtility {
    /// The language the utility was made for.
    pub language: u32,
}

/// Bitmask of language ids 0..=35 whose decimal separator is a comma.
const DECIMAL_COMMA_LANGUAGES: u64 = 0x8_0001_6ff8;
/// Bitmask of language ids 0..=35 whose decimal separator is a point, reported as true.
const DECIMAL_POINT_LANGUAGES: u64 = 0x1e_9006;

impl LanguageUtility {
    /// Writes the decimal separator for this utility's language; see [`decimal_separator`].
    pub fn get_decimal_separator(&self, out: &mut crate::EngineString) -> bool {
        decimal_separator(self.language, out)
    }
}

/// Formats `value` into `out` using `format` as a printf-style format. A free function that does not read the utility. Always returns true. The variadic call carries only the double, so only the double is passed; a format asking for other argument types would read unspecified integer registers.
pub fn make_formatted_number_string(value: f64, out: &mut crate::EngineString, format: &crate::EngineString) -> bool {
    out.sprintf(format.to_char().as_bytes(), &[crate::string::SprintfArg::Double(value)]);
    true
}

/// Writes the decimal separator for a language. Languages above 35 give "." and false. Within 0..=35, a language in the comma mask gives "," and true, a language in the point mask gives "." and true, and the rest give "." and false. The separator is written through the string's `FromChar`.
pub fn decimal_separator(language: u32, out: &mut crate::EngineString) -> bool {
    let (sep, known) = if language > 35 {
        (".", false)
    } else if (DECIMAL_COMMA_LANGUAGES >> language) & 1 != 0 {
        (",", true)
    } else if (DECIMAL_POINT_LANGUAGES >> language) & 1 != 0 {
        (".", true)
    } else {
        (".", false)
    };
    *out = crate::EngineString::from_str(sep);
    known
}

/// Formats a time as text for the language. The hour wraps modulo 24 when above 23; minute and second wrap modulo 60 when above 59 (C `int` arithmetic). The layout depends on the language and on whether minute and second are negative. Numbers print as unsigned, so a negative hour prints as unsigned. The text is written through the string's `FromChar`. Always returns true.
pub fn make_time_string(language: u32, hour: i32, minute: i32, second: i32, out: &mut crate::EngineString) -> bool {
    let h = if hour <= 23 { hour } else { hour.wrapping_sub((hour / 24).wrapping_mul(24)) };
    let m = if minute <= 59 { minute } else { minute % 60 };
    let s = if second <= 59 { second } else { second % 60 };
    let (hu, mu, su) = (h.cast_unsigned(), m.cast_unsigned(), s.cast_unsigned());
    let text = match language {
        2 | 3 | 4 | 10 | 16 | 29 => {
            if s < 0 {
                if m < 0 { format!("{hu:02}:00") } else { format!("{hu:02}:{mu:02}") }
            } else {
                format!("{hu:02}:{mu:02}:{su:02}")
            }
        }
        8 | 9 | 36 | 39 | 40 => {
            if s < 0 {
                if m < 0 { format!("{hu:02}:00") } else { format!("{hu:02}.{mu:02}") }
            } else {
                format!("{hu:02}.{mu:02}.{su:02}")
            }
        }
        5 | 28 => {
            if s < 0 {
                if m < 0 { format!("{hu}:00") } else { format!("{hu}.{mu:02}") }
            } else {
                format!("{hu}.{mu:02}.{su:02}")
            }
        }
        1 | 42 => {
            let ampm = if h < 12 { "am" } else { "pm" };
            let h12 = (if h == 0 {
                12
            } else if h <= 12 {
                h
            } else {
                h.wrapping_sub(12)
            })
            .cast_unsigned();
            if s < 0 {
                if m < 0 { format!("{h12} {ampm}") } else { format!("{h12}:{mu:02} {ampm}") }
            } else {
                format!("{h12}:{mu:02}:{su:02} {ampm}")
            }
        }
        _ => {
            if s < 0 {
                if m < 0 { format!("{hu}:00") } else { format!("{hu}:{mu:02}") }
            } else {
                format!("{hu}:{mu:02}:{su:02}")
            }
        }
    };
    *out = crate::EngineString::from_str(&text);
    true
}

/// Non-breaking space (U+00A0), stored as the UTF-8 bytes C2 A0. Set at initialisation; the UTF-8 conversion step there does nothing because the framework code page is 8.
pub const UTILITY_SPACE: &[u8] = b"\xc2\xa0";

/// The text of a string as bytes (decoding these bytes gives the original's string).
/// Unlike the original game, `EngineString` holds UTF-8, so the Latin-1 month names (b"F\xe9vrier")
/// become U+FFFD where they reach an `EngineString`; the bytes stay exact up to that point.
pub fn from_bytes(bytes: &[u8]) -> crate::EngineString {
    crate::EngineString::from_str(&String::from_utf8_lossy(bytes))
}

/// Month names indexed by language (ids 1..=35) and month (1..=12). `None` marks a case with no name, which writes nothing. Bytes are stored as-is (Latin-1 for the European names). Language 15 has no February entry; this quirk is kept deliberately.
const MONTH_NAMES: [[Option<&[u8]>; 12]; 35] = [
    // 1
    [
        Some(b"January"),
        Some(b"February"),
        Some(b"March"),
        Some(b"April"),
        Some(b"May"),
        Some(b"June"),
        Some(b"July"),
        Some(b"August"),
        Some(b"September"),
        Some(b"October"),
        Some(b"November"),
        Some(b"December"),
    ],
    // 2
    [
        Some(b"January"),
        Some(b"February"),
        Some(b"March"),
        Some(b"April"),
        Some(b"May"),
        Some(b"June"),
        Some(b"July"),
        Some(b"August"),
        Some(b"September"),
        Some(b"October"),
        Some(b"November"),
        Some(b"December"),
    ],
    // 3
    [
        Some(b"janvier"),
        Some(b"F\xe9vrier"),
        Some(b"mars"),
        Some(b"avril"),
        Some(b"mai"),
        Some(b"juin"),
        Some(b"juillet"),
        Some(b"Ao\xfbt"),
        Some(b"septembre"),
        Some(b"octobre"),
        Some(b"novembre"),
        Some(b"D\xe9cembre"),
    ],
    // 4
    [
        Some(b"Januar"),
        Some(b"Februar"),
        Some(b"M\xe4rz"),
        Some(b"April"),
        Some(b"Mai"),
        Some(b"Juni"),
        Some(b"Juli"),
        Some(b"August"),
        Some(b"September"),
        Some(b"Oktober"),
        Some(b"November"),
        Some(b"Dezember"),
    ],
    // 5
    [
        Some(b"Gennaio"),
        Some(b"Febbraio"),
        Some(b"Marzo"),
        Some(b"Aprile"),
        Some(b"Maggio"),
        Some(b"Giugno"),
        Some(b"Luglio"),
        Some(b"Agosto"),
        Some(b"Settembre"),
        Some(b"Ottobre"),
        Some(b"Novembre"),
        Some(b"Dicembre"),
    ],
    // 6
    [
        Some(b"Enero"),
        Some(b"Febrero"),
        Some(b"Marzo"),
        Some(b"Abril"),
        Some(b"Mayo"),
        Some(b"Junio"),
        Some(b"Julio"),
        Some(b"Agosto"),
        Some(b"Septiembre"),
        Some(b"Octubre"),
        Some(b"Noviembre"),
        Some(b"Diciembre"),
    ],
    // 7
    [
        Some(b"Januari"),
        Some(b"Februari"),
        Some(b"Maart"),
        Some(b"April"),
        Some(b"Mei"),
        Some(b"Juni"),
        Some(b"Juli"),
        Some(b"Augustus"),
        Some(b"September"),
        Some(b"Oktober"),
        Some(b"November"),
        Some(b"December"),
    ],
    // 8
    [
        Some(b"januar"),
        Some(b"februar"),
        Some(b"marts"),
        Some(b"april"),
        Some(b"maj"),
        Some(b"juni"),
        Some(b"juli"),
        Some(b"august"),
        Some(b"september"),
        Some(b"oktober"),
        Some(b"november"),
        Some(b"december"),
    ],
    // 9
    [
        Some(b"Januari"),
        Some(b"Februari"),
        Some(b"Mars"),
        Some(b"April"),
        Some(b"Maj"),
        Some(b"Juni"),
        Some(b"Juli"),
        Some(b"Augusti"),
        Some(b"September"),
        Some(b"Oktober"),
        Some(b"November"),
        Some(b"December"),
    ],
    // 10
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 11
    [
        Some(b"tamikuu"),
        Some(b"helmikuu"),
        Some(b"maaliskuu"),
        Some(b"huhtikuu"),
        Some(b"toukokuu"),
        Some(b"kes\xe4kuu"),
        Some(b"hein\xe4kuu"),
        Some(b"elokuu"),
        Some(b"syyskuu"),
        Some(b"lokakuu"),
        Some(b"marraskuu"),
        Some(b"joulukuu"),
    ],
    // 12
    [
        Some(b"January"),
        Some(b"February"),
        Some(b"March"),
        Some(b"April"),
        Some(b"May"),
        Some(b"June"),
        Some(b"July"),
        Some(b"August"),
        Some(b"September"),
        Some(b"October"),
        Some(b"November"),
        Some(b"December"),
    ],
    // 13
    [
        Some(b"January"),
        Some(b"February"),
        Some(b"March"),
        Some(b"April"),
        Some(b"May"),
        Some(b"June"),
        Some(b"July"),
        Some(b"August"),
        Some(b"September"),
        Some(b"October"),
        Some(b"November"),
        Some(b"December"),
    ],
    // 14
    [
        Some(b"Janeiro"),
        Some(b"Fevereiro"),
        Some(b"Mar\xe7o"),
        Some(b"Abril"),
        Some(b"Maio"),
        Some(b"Junho"),
        Some(b"Julho"),
        Some(b"Agosto"),
        Some(b"Setembro"),
        Some(b"Outubro"),
        Some(b"Novembro"),
        Some(b"Dezembro"),
    ],
    // 15
    [
        Some(b"1 \xe6\x9c\x88"),
        None,
        Some(b"3 \xe6\x9c\x88"),
        Some(b"4 \xe6\x9c\x88"),
        Some(b"5 \xe6\x9c\x88"),
        Some(b"6 \xe6\x9c\x88"),
        Some(b"7 \xe6\x9c\x88"),
        Some(b"8 \xe6\x9c\x88"),
        Some(b"9 \xe6\x9c\x88"),
        Some(b"10 \xe6\x9c\x88"),
        Some(b"11 \xe6\x9c\x88"),
        Some(b"12 \xe6\x9c\x88"),
    ],
    // 16
    [
        Some(b"Stycze\xf1"),
        Some(b"Luty"),
        Some(b"Marzec"),
        Some(b"Kwiecie\xf1"),
        Some(b"Maj"),
        Some(b"Czerwiec"),
        Some(b"Lipiec"),
        Some(b"Sierpie\xf1"),
        Some(b"Wrzesie\xf1"),
        Some(b"Pa\xc2\x9fdziernik"),
        Some(b"Listopad"),
        Some(b"Grudzie\xf1"),
    ],
    // 17
    [
        Some(b"1\xe6\x9c\x88"),
        Some(b"2\xe6\x9c\x88"),
        Some(b"3\xe6\x9c\x88"),
        Some(b"4\xe6\x9c\x88"),
        Some(b"5\xe6\x9c\x88"),
        Some(b"6\xe6\x9c\x88"),
        Some(b"7\xe6\x9c\x88"),
        Some(b"8\xe6\x9c\x88"),
        Some(b"9\xe6\x9c\x88"),
        Some(b"10\xe6\x9c\x88"),
        Some(b"11\xe6\x9c\x88"),
        Some(b"12\xe6\x9c\x88"),
    ],
    // 18
    [
        Some(b"1\xe6\x9c\x88"),
        Some(b"2\xe6\x9c\x88"),
        Some(b"3\xe6\x9c\x88"),
        Some(b"4\xe6\x9c\x88"),
        Some(b"5\xe6\x9c\x88"),
        Some(b"6\xe6\x9c\x88"),
        Some(b"7\xe6\x9c\x88"),
        Some(b"8\xe6\x9c\x88"),
        Some(b"9\xe6\x9c\x88"),
        Some(b"10\xe6\x9c\x88"),
        Some(b"11\xe6\x9c\x88"),
        Some(b"12\xe6\x9c\x88"),
    ],
    // 19
    [
        Some(b"January"),
        Some(b"February"),
        Some(b"March"),
        Some(b"April"),
        Some(b"May"),
        Some(b"June"),
        Some(b"July"),
        Some(b"August"),
        Some(b"September"),
        Some(b"October"),
        Some(b"November"),
        Some(b"December"),
    ],
    // 20
    [
        Some(b"1\xec\x9b\x94"),
        Some(b"\xec\x9d\xb4\xec\x9b\x94"),
        Some(b"3\xec\x9b\x94"),
        Some(b"4\xec\x9b\x94"),
        Some(b"\xec\x98\xa4\xec\x9b\x94"),
        Some(b"\xec\x9c\xa0\xec\x9b\x94"),
        Some(b"\xec\xb9\xa0\xec\x9b\x94"),
        Some(b"\xed\x8c\x94\xec\x9b\x94"),
        Some(b"9\xec\x9b\x94"),
        Some(b"10\xec\x9b\x94"),
        Some(b"11\xec\x9b\x94"),
        Some(b"\xec\x8b\xad\xec\x9d\xb4\xec\x9b\x94"),
    ],
    // 21
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 22
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 23
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 24
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 25
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 26
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 27
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 28
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 29
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 30
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 31
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 32
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 33
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 34
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 35
    [
        Some(b"Janeiro"),
        Some(b"Fevereiro"),
        Some(b"Mar\xe7o"),
        Some(b"Abril"),
        Some(b"Maio"),
        Some(b"Junho"),
        Some(b"Julho"),
        Some(b"Agosto"),
        Some(b"Setembro"),
        Some(b"Outubro"),
        Some(b"Novembro"),
        Some(b"Dezembro"),
    ],
];
/// Abbreviated month names, with the same layout as [`MONTH_NAMES`].
const ABBR_MONTH_NAMES: [[Option<&[u8]>; 12]; 35] = [
    // 1
    [
        Some(b"Jan"),
        Some(b"Feb"),
        Some(b"Mar"),
        Some(b"Apr"),
        Some(b"May"),
        Some(b"Jun"),
        Some(b"Jul"),
        Some(b"Aug"),
        Some(b"Sep"),
        Some(b"Oct"),
        Some(b"Nov"),
        Some(b"Dec"),
    ],
    // 2
    [
        Some(b"Jan"),
        Some(b"Feb"),
        Some(b"Mar"),
        Some(b"Apr"),
        Some(b"May"),
        Some(b"Jun"),
        Some(b"Jul"),
        Some(b"Aug"),
        Some(b"Sep"),
        Some(b"Oct"),
        Some(b"Nov"),
        Some(b"Dec"),
    ],
    // 3
    [
        Some(b"jan"),
        Some(b"F\xe9v"),
        Some(b"mar"),
        Some(b"Avr"),
        Some(b"mai"),
        Some(b"juin"),
        Some(b"juil"),
        Some(b"Ao\xfbt"),
        Some(b"sept"),
        Some(b"oct"),
        Some(b"nov"),
        Some(b"D\xe9c"),
    ],
    // 4
    [
        Some(b"Jan"),
        Some(b"Feb"),
        Some(b"M\xe4r"),
        Some(b"Apr"),
        Some(b"Mai"),
        Some(b"Jun"),
        Some(b"Jul"),
        Some(b"Aug"),
        Some(b"Sep"),
        Some(b"Okt"),
        Some(b"Nov"),
        Some(b"Dez"),
    ],
    // 5
    [
        Some(b"Gen"),
        Some(b"Feb"),
        Some(b"Mar"),
        Some(b"Apr"),
        Some(b"Mag"),
        Some(b"Giu"),
        Some(b"Lug"),
        Some(b"Ago"),
        Some(b"Set"),
        Some(b"Ott"),
        Some(b"Nov"),
        Some(b"Dic"),
    ],
    // 6
    [
        Some(b"En"),
        Some(b"Feb"),
        Some(b"Mar"),
        Some(b"Abr"),
        Some(b"Mayo"),
        Some(b"Jun"),
        Some(b"Jul"),
        Some(b"Ag"),
        Some(b"Sep"),
        Some(b"Oct"),
        Some(b"Nov"),
        Some(b"Dic"),
    ],
    // 7
    [
        Some(b"Jan"),
        Some(b"Feb"),
        Some(b"Mrt"),
        Some(b"Apr"),
        Some(b"Mei"),
        Some(b"Jun"),
        Some(b"Jul"),
        Some(b"Aug"),
        Some(b"Sep"),
        Some(b"Okt"),
        Some(b"Nov"),
        Some(b"Dec"),
    ],
    // 8
    [
        Some(b"Jan"),
        Some(b"Feb"),
        Some(b"Mar"),
        Some(b"Apr"),
        Some(b"May"),
        Some(b"Jun"),
        Some(b"Jul"),
        Some(b"Aug"),
        Some(b"Sep"),
        Some(b"Oct"),
        Some(b"Nov"),
        Some(b"Dec"),
    ],
    // 9
    [
        Some(b"Jan"),
        Some(b"Feb"),
        Some(b"Mar"),
        Some(b"Apr"),
        Some(b"Maj"),
        Some(b"Jun"),
        Some(b"Jul"),
        Some(b"Aug"),
        Some(b"Sep"),
        Some(b"Okt"),
        Some(b"Nov"),
        Some(b"Dec"),
    ],
    // 10
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 11
    [
        Some(b"Jan"),
        Some(b"Feb"),
        Some(b"Mar"),
        Some(b"Apr"),
        Some(b"May"),
        Some(b"Jun"),
        Some(b"Jul"),
        Some(b"Aug"),
        Some(b"Sep"),
        Some(b"Oct"),
        Some(b"Nov"),
        Some(b"Dec"),
    ],
    // 12
    [
        Some(b"Jan"),
        Some(b"Feb"),
        Some(b"Mar"),
        Some(b"Apr"),
        Some(b"May"),
        Some(b"Jun"),
        Some(b"Jul"),
        Some(b"Aug"),
        Some(b"Sep"),
        Some(b"Oct"),
        Some(b"Nov"),
        Some(b"Dec"),
    ],
    // 13
    [
        Some(b"Jan"),
        Some(b"Feb"),
        Some(b"Mar"),
        Some(b"Apr"),
        Some(b"May"),
        Some(b"Jun"),
        Some(b"Jul"),
        Some(b"Aug"),
        Some(b"Sep"),
        Some(b"Oct"),
        Some(b"Nov"),
        Some(b"Dec"),
    ],
    // 14
    [
        Some(b"Jan"),
        Some(b"Fev"),
        Some(b"Mar"),
        Some(b"Abr"),
        Some(b"Mai"),
        Some(b"Jun"),
        Some(b"Jul"),
        Some(b"Ago"),
        Some(b"Set"),
        Some(b"Out"),
        Some(b"Nov"),
        Some(b"Dez"),
    ],
    // 15
    [
        Some(b"1 \xe6\x9c\x88"),
        Some(b"2 \xe6\x9c\x88"),
        Some(b"3 \xe6\x9c\x88"),
        Some(b"4 \xe6\x9c\x88"),
        Some(b"5 \xe6\x9c\x88"),
        Some(b"6 \xe6\x9c\x88"),
        Some(b"7 \xe6\x9c\x88"),
        Some(b"8 \xe6\x9c\x88"),
        Some(b"9 \xe6\x9c\x88"),
        Some(b"10 \xe6\x9c\x88"),
        Some(b"11 \xe6\x9c\x88"),
        Some(b"12 \xe6\x9c\x88"),
    ],
    // 16
    [
        Some(b"Sty"),
        Some(b"Lut"),
        Some(b"Mar"),
        Some(b"Kwi"),
        Some(b"Maj"),
        Some(b"Cze"),
        Some(b"Lip"),
        Some(b"Sie"),
        Some(b"Wrz"),
        Some(b"Pa\x9f"),
        Some(b"Lis"),
        Some(b"Gru"),
    ],
    // 17
    [
        Some(b"1\xe6\x9c\x88"),
        Some(b"2\xe6\x9c\x88"),
        Some(b"3\xe6\x9c\x88"),
        Some(b"4\xe6\x9c\x88"),
        Some(b"5\xe6\x9c\x88"),
        Some(b"6\xe6\x9c\x88"),
        Some(b"7\xe6\x9c\x88"),
        Some(b"8\xe6\x9c\x88"),
        Some(b"9\xe6\x9c\x88"),
        Some(b"10\xe6\x9c\x88"),
        Some(b"11\xe6\x9c\x88"),
        Some(b"12\xe6\x9c\x88"),
    ],
    // 18
    [
        Some(b"1\xe6\x9c\x88"),
        Some(b"2\xe6\x9c\x88"),
        Some(b"3\xe6\x9c\x88"),
        Some(b"4\xe6\x9c\x88"),
        Some(b"5\xe6\x9c\x88"),
        Some(b"6\xe6\x9c\x88"),
        Some(b"7\xe6\x9c\x88"),
        Some(b"8\xe6\x9c\x88"),
        Some(b"9\xe6\x9c\x88"),
        Some(b"10\xe6\x9c\x88"),
        Some(b"11\xe6\x9c\x88"),
        Some(b"12\xe6\x9c\x88"),
    ],
    // 19
    [
        Some(b"Jan"),
        Some(b"Feb"),
        Some(b"Mar"),
        Some(b"Apr"),
        Some(b"May"),
        Some(b"Jun"),
        Some(b"Jul"),
        Some(b"Aug"),
        Some(b"Sep"),
        Some(b"Oct"),
        Some(b"Nov"),
        Some(b"Dec"),
    ],
    // 20
    [
        Some(b"1\xec\x9b\x94"),
        Some(b"\xec\x9d\xb4\xec\x9b\x94"),
        Some(b"3\xec\x9b\x94"),
        Some(b"4\xec\x9b\x94"),
        Some(b"\xec\x98\xa4\xec\x9b\x94"),
        Some(b"\xec\x9c\xa0\xec\x9b\x94"),
        Some(b"\xec\xb9\xa0\xec\x9b\x94"),
        Some(b"\xed\x8c\x94\xec\x9b\x94"),
        Some(b"9\xec\x9b\x94"),
        Some(b"10\xec\x9b\x94"),
        Some(b"11\xec\x9b\x94"),
        Some(b"\xec\x8b\xad\xec\x9d\xb4\xec\x9b\x94"),
    ],
    // 21
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 22
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 23
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 24
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 25
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 26
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 27
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 28
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 29
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 30
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 31
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 32
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 33
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 34
    [None, None, None, None, None, None, None, None, None, None, None, None],
    // 35
    [
        Some(b"Jan"),
        Some(b"Fev"),
        Some(b"Mar"),
        Some(b"Abr"),
        Some(b"Mai"),
        Some(b"Jun"),
        Some(b"Jul"),
        Some(b"Ago"),
        Some(b"Set"),
        Some(b"Out"),
        Some(b"Nov"),
        Some(b"Dez"),
    ],
];

/// Shared tail for the month-name and currency-symbol lookups: an empty result is replaced by "Untranslated" and returns false. The UTF-8 conversion step then does nothing, since the framework code page is 8.
fn untranslated_tail(out: &mut Vec<u8>) -> bool {
    if out.is_empty() {
        *out = b"Untranslated".to_vec();
        false
    } else {
        true
    }
}

fn month_table(table: &[[Option<&'static [u8]>; 12]; 35], language: u32, month: u8, out: &mut Vec<u8>) -> bool {
    let l = language.wrapping_sub(1);
    let m = month.wrapping_sub(1);
    if l <= 0x22
        && m <= 0xb
        && let Some(s) = table[l as usize][m as usize]
    {
        *out = s.to_vec();
    }
    untranslated_tail(out)
}

/// Writes the month name for `month` (1..=12) in `language` through the string's `FromChar`. A case without a name leaves `out` unchanged. An empty result becomes "Untranslated" and returns false.
pub fn get_month_name(language: u32, month: u8, out: &mut Vec<u8>) -> bool {
    month_table(&MONTH_NAMES, language, month, out)
}

/// Writes the abbreviated month name; works like [`get_month_name`] but uses [`ABBR_MONTH_NAMES`].
pub fn get_abbr_month_name(language: u32, month: u8, out: &mut Vec<u8>) -> bool {
    month_table(&ABBR_MONTH_NAMES, language, month, out)
}

/// Writes the currency symbol for the language. Only the constructors set `f14`, always to false, so in practice the symbol is "$". When `f14` is set, languages with (language-1) <= 0x25 pick their symbol from a table; the euro is the bytes E2 2C 82 2C AC (a quirk kept). Other languages leave `out` unchanged. The shared untranslated tail then applies.
pub fn get_currency_symbol(language: u32, f14: bool, out: &mut Vec<u8>) -> bool {
    let sym: Option<&[u8]> = if f14 {
        match language {
            3..=8 | 10 | 11 | 14 | 27 | 38 => Some(b"\xe2,\x82,\xac"),
            1 | 17 | 18 => Some(b"$"),
            9 | 29 => Some(b"kr"),
            2 => Some(b"\xc2\xa3"),
            12 => Some(b"\xe2\x82\xaa"),
            13 => Some(b"\xd0\xb1"),
            15 => Some(b"\xc2\xa5"),
            16 => Some(b"\xc5\x82"),
            19 => Some(b"\xe0\xb8\xbf"),
            20 => Some(b"\\"),
            26 => Some(b"K\xc4\x8d{"),
            28 => Some(b"FT"),
            30 => Some(b"Lei"),
            33 => Some(b"Lek"),
            34 => Some(b"TL"),
            35 => Some(b"Esc."),
            _ => None,
        }
    } else {
        Some(b"$")
    };
    if let Some(s) = sym {
        *out = s.to_vec();
    }
    untranslated_tail(out)
}

/// Whether the currency symbol comes before the amount: for language-1 <= 34, reads bit (language-1) of 25770805971; otherwise false.
pub fn does_currency_symbol_precede_amount(language: u32) -> bool {
    let v = language.wrapping_sub(1);
    v <= 34 && (0x6_000f_4ad3u64 >> v) & 1 != 0
}

/// Whether a space goes between the currency symbol and the amount: for language-1 <= 34, reads bit (language-1) of 34358736380; otherwise true.
pub fn is_space_between_currency_symbol_and_amount(language: u32) -> bool {
    let v = language.wrapping_sub(1);
    if v <= 34 { (0x7_fff0_b5fcu64 >> v) & 1 != 0 } else { true }
}

/// Writes the thousands separator. Languages above 35 give "," and false. Within 0..=35: a language in the bitmask 0x8000063f8 gives "."; one in 0x1e9006 gives ","; one in 0x10c00 gives the utility's space string ([`UTILITY_SPACE`]); these are all true. The rest give "," and false.
pub fn get_thousand_separator(language: u32, out: &mut Vec<u8>) -> bool {
    let l = u64::from(language);
    let (sep, known): (&[u8], bool) = if l > 35 {
        (b",", false)
    } else if (0x8_0000_63f8u64 >> l) & 1 != 0 {
        (b".", true)
    } else if (0x1e_9006u64 >> l) & 1 != 0 {
        (b",", true)
    } else if (0x1_0c00u64 >> l) & 1 != 0 {
        (UTILITY_SPACE, true)
    } else {
        (b",", false)
    };
    *out = sep.to_vec();
    known
}

/// The digit grouping `MakeMoneyString` and `MakeNumberString` share: `Sprintf("%lld", v > 0 ? v :
/// -v)` (so `i64::MIN` keeps its '-'), then while the remaining length is above 3 (`cmpl $0x3;
/// jg`), Mid(len - rem, rem % 3 or 3) and the thousand separator; then Right(rem).
fn group_digits(language: u32, value: i64) -> Vec<u8> {
    let abs = if value > 0 { value } else { value.wrapping_neg() };
    let digits = crate::string::sprintf(0, b"%lld", &[crate::string::SprintfArg::Int(abs.cast_unsigned())]);
    let mut sep = Vec::new();
    get_thousand_separator(language, &mut sep);
    let len = digits.len().trunc::<i32>();
    let mut grouped = Vec::new();
    let mut rem = len;
    while rem >= 4 {
        let g = rem.cast_unsigned() % 3;
        let g = (if g == 0 { 3 } else { g }).cast_signed();
        let start = (len - rem).wrap::<usize>();
        grouped.extend_from_slice(&digits[start..start + g.wrap::<usize>()]);
        grouped.extend_from_slice(&sep);
        rem -= g;
    }
    grouped.extend_from_slice(&digits[(len - rem).wrap::<usize>()..]);
    grouped
}

/// Formats `value` as money for the language, grouping the digits with the thousands separator. The symbol goes before or after the digits as `does_currency_symbol_precede_amount` decides, with a space between when `is_space_between_currency_symbol_and_amount` says so. `symbol` is used if given, otherwise the currency symbol (see [`get_currency_symbol`], using `f14`). Negative values: languages 8 and 12 give symbol, space, "-", then digits; language 10 gives symbol, "-", then digits; the others put "-" before the whole text. Always succeeds; the result is written through the string's `FromChar`.
pub fn make_money_string(language: u32, f14: bool, value: i64, symbol: Option<&[u8]>) -> Vec<u8> {
    let grouped = group_digits(language, value);
    let symbol_of = || -> Vec<u8> {
        if let Some(s) = symbol {
            s.to_vec()
        } else {
            let mut s = Vec::new();
            get_currency_symbol(language, f14, &mut s);
            s
        }
    };
    let mut text = Vec::new();
    if does_currency_symbol_precede_amount(language) {
        text = symbol_of();
        if is_space_between_currency_symbol_and_amount(language) {
            text.extend_from_slice(UTILITY_SPACE);
        }
        text.extend_from_slice(&grouped);
    } else {
        text.extend_from_slice(&grouped);
        if is_space_between_currency_symbol_and_amount(language) {
            text.extend_from_slice(UTILITY_SPACE);
        }
        text.extend_from_slice(&symbol_of());
    }
    if value < 0 {
        match language {
            8 | 12 => {
                let mut t = symbol_of();
                t.extend_from_slice(UTILITY_SPACE);
                t.push(b'-');
                t.extend_from_slice(&grouped);
                t
            }
            10 => {
                let mut t = symbol_of();
                t.push(b'-');
                t.extend_from_slice(&grouped);
                t
            }
            _ => {
                let mut t = b"-".to_vec();
                t.extend_from_slice(&text);
                t
            }
        }
    } else {
        text
    }
}

/// The 21 conversion characters that the formatted-money scan looks for.
const FORMATTED_MONEY_CONVERSIONS: &[u8; 21] = b"fegEGcCdiouxXnpsSlLIh";

/// Finds `needle` in `hay` starting at `pos`. Returns None when `pos` is past the end; an empty needle returns `pos`; otherwise a forward search from `pos`.
fn find(hay: &[u8], needle: &[u8], pos: usize) -> Option<usize> {
    if hay.len() < pos {
        return None;
    }
    if needle.is_empty() {
        return Some(pos);
    }
    hay[pos..].windows(needle.len()).position(|w| w == needle).map(|i| i + pos)
}

/// The two `Find("%%", at + 1, true)` / `Erase(at, 1)` loops of `MakeFormattedMoneyString`: the
/// first search starts at 1, so a "%%" at index 0 stays (bug kept).
fn collapse_percent_pairs(s: &mut Vec<u8>) {
    let mut at = 0usize;
    while let Some(i) = find(s, b"%%", at + 1) {
        s.remove(i);
        at = i;
    }
}

/// Formats a money amount from a printf-style template. `out` is cleared first.
/// The first '%' not followed by another '%' splits the template: each "%%" pair is skipped, and a '%' within the last two bytes is taken as is. The text before it is the prefix; the spec starts at it. The spec's first conversion character must be one of "fegEG", otherwise the result is false. The suffix is what follows that character. In the prefix and suffix, "%%" becomes "%".
/// The number is formatted with the spec from the absolute value. If the thousands separator is non-empty, it is inserted every 3 digits, counting left from the first byte that is not a digit or space (or from the end), stopping at a space. The template is built by `make_money_string` for the sign (-1 if negative, else 1) with the symbol; its first "1" is replaced with the number. The output is prefix, template, suffix, and the result is true. A template with no usable '%' gives false.
pub fn make_formatted_money_string(
    x: f64,
    out: &mut Vec<u8>,
    fmt: &[u8],
    sep: &[u8],
    money: &mut dyn FnMut(i64) -> Option<Vec<u8>>,
) -> bool {
    out.clear();
    let n = fmt.len().trunc::<u32>();
    let mut at = find(fmt, b"%", 0);
    let pct_pos = loop {
        let Some(pct_pos) = at else { return false };
        // `v7 >= v6 - 2`: unsigned int arithmetic, so a format shorter than 2 never takes it.
        if pct_pos as u64 >= u64::from(n.wrapping_sub(2)) || fmt.get(pct_pos + 1) != Some(&b'%') {
            break pct_pos;
        }
        at = find(fmt, b"%", pct_pos + 2);
    };
    let mut prefix = if pct_pos != 0 { fmt[..pct_pos].to_vec() } else { Vec::new() };
    let mut spec = fmt[pct_pos..].to_vec();
    let Some(conv) = spec.iter().position(|b| FORMATTED_MONEY_CONVERSIONS.contains(b)) else { return false };
    if !b"fegEG".contains(&spec[conv]) {
        return false;
    }
    let mut suffix = spec[conv + 1..].to_vec();
    spec.truncate(conv + 1);
    collapse_percent_pairs(&mut prefix);
    collapse_percent_pairs(&mut suffix);
    let mut num = crate::string::sprintf(0, &spec, &[crate::string::SprintfArg::Double(if 0.0 < x { x } else { -x })]);
    if !sep.is_empty() {
        let end = num.iter().position(|&b| !(b == b' ' || b.is_ascii_digit())).unwrap_or(num.len());
        let mut sep_pos = end.wrap::<i64>() - 3;
        while sep_pos > 0 {
            if num[(sep_pos - 1).wrap::<usize>()] == b' ' {
                break;
            }
            num.splice(sep_pos.wrap::<usize>()..sep_pos.wrap::<usize>(), sep.iter().copied());
            sep_pos -= 3;
        }
    }
    let Some(mut tmpl) = money(if x < 0.0 { -1 } else { 1 }) else { return false };
    out.extend_from_slice(&prefix);
    // The template always contains a "1", which is replaced with the number.
    if let Some(i) = find(&tmpl, b"1", 0) {
        tmpl.splice(i..=i, num.iter().copied());
    }
    out.extend_from_slice(&tmpl);
    out.extend_from_slice(&suffix);
    true
}

/// Formats `value` with thousands grouping. A negative value gets "-" before the digits for languages up to 20 that have a bit in the mask 0x1fb7fe, and after them for language 11. For other languages the result is empty, because the output is never assigned (a quirk kept deliberately). Always succeeds.
pub fn make_number_string(language: u32, value: i64) -> Vec<u8> {
    let grouped = group_digits(language, value);
    if value < 0 {
        if language <= 20 {
            if (0x1f_b7feu32 >> language) & 1 != 0 {
                let mut t = b"-".to_vec();
                t.extend_from_slice(&grouped);
                return t;
            }
            if language == 11 {
                let mut t = grouped;
                t.push(b'-');
                return t;
            }
        }
        Vec::new()
    } else {
        grouped
    }
}

/// Formats a date for the language. A format of 2 or more (taken as unsigned) also looks up the full and abbreviated month names for `month` (as u8). The year is zero-padded to two to five digits by size (<= 99, <= 999, <= 9999, otherwise five). The language selects a group of six formats. A format above 5 gives None and leaves `out` untouched; otherwise the text is written through the string's `FromChar`.
pub fn make_date_string(language: u32, month: i32, day: i32, year: u32, format: i32) -> Option<Vec<u8>> {
    use crate::string::{
        SprintfArg::{Int, Str},
        sprintf,
    };
    let (mut name, mut abbr) = (Vec::new(), Vec::new());
    if format.cast_unsigned() >= 2 {
        get_month_name(language, month.trunc::<u8>(), &mut name);
        get_abbr_month_name(language, month.trunc::<u8>(), &mut abbr);
    }
    let y = if year <= 99 {
        sprintf(0, b"%02u", &[Int(u64::from(year))])
    } else if year <= 999 {
        sprintf(0, b"%03u", &[Int(u64::from(year))])
    } else if year <= 9999 {
        sprintf(0, b"%04u", &[Int(u64::from(year))])
    } else {
        sprintf(0, b"%05u", &[Int(u64::from(year))])
    };
    if format.cast_unsigned() > 5 {
        return None;
    }
    let (m, d) = (Int(u64::from(month.cast_unsigned())), Int(u64::from(day.cast_unsigned())));
    let (y, n, a) = (Str(&y), Str(&name), Str(&abbr));
    let text = match language.cast_signed() {
        2 | 3 | 5 | 6 | 13 | 19 | 35 | 4 | 10 | 11 | 16 | 7 | 8 | 9 | 14 => {
            let sep: &[u8] = match language {
                4 | 10 | 11 | 16 => b".",
                7 | 8 | 9 | 14 => b"-",
                _ => b"/",
            };
            match format {
                0 => sprintf(0, &[b"%u", sep, b"%u", sep, b"%s"].concat(), &[d, m, y]),
                1 => sprintf(0, &[b"%u", sep, b"%s"].concat(), &[m, y]),
                2 => sprintf(0, b"%u %s, %s", &[d, n, y]),
                3 => sprintf(0, b"%s %s", &[n, y]),
                4 => sprintf(0, b"%u %s., %s", &[d, a, y]),
                _ => sprintf(0, b"%s. %s", &[a, y]),
            }
        }
        15 => match format {
            0 => sprintf(0, b"%s/%u/%u", &[y, m, d]),
            1 => sprintf(0, b"%s/%u", &[y, m]),
            2 => sprintf(0, b"%s.%s.%u", &[y, n, d]),
            3 => sprintf(0, b"%s.%s", &[y, n]),
            4 => sprintf(0, b"%s.%s.%u", &[y, a, d]),
            _ => sprintf(0, b"%s.%s", &[y, a]),
        },
        17 | 18 | 20 => match format {
            0 => sprintf(0, b"%s-%u-%u", &[y, m, d]),
            1 => sprintf(0, b"%s-%u", &[y, m]),
            2 => sprintf(0, b"%s %s %u", &[y, n, d]),
            3 => sprintf(0, b"%s %s", &[y, n]),
            4 => sprintf(0, b"%s %s %u", &[y, a, d]),
            _ => sprintf(0, b"%s %s", &[y, a]),
        },
        // The languages -1, 0, 1, 12, 21..=34 and the rest all give the same text.
        _ => match format {
            0 => sprintf(0, b"%u/%u/%s", &[m, d, y]),
            1 => sprintf(0, b"%u/%s", &[m, y]),
            2 => sprintf(0, b"%s %u, %s", &[n, d, y]),
            3 => sprintf(0, b"%s %s", &[n, y]),
            4 => sprintf(0, b"%s. %u, %s", &[a, d, y]),
            _ => sprintf(0, b"%s. %s", &[a, y]),
        },
    };
    Some(text)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod name_lookup_tests {
    use super::*;

    /// A language name given without its spaces (`-l:UKEnglish`) names the same language.
    #[test]
    fn english_name_lookup_ignores_spaces() {
        let lm = LanguageManager::new();
        let spaced = lm.get_language_id_from_english_name("UK English");
        assert!(spaced.is_some());
        assert_eq!(lm.get_language_id_from_english_name("UKEnglish"), spaced);
        assert_eq!(lm.get_language_id_from_english_name("ukenglish"), spaced);
        assert_eq!(lm.get_language_id_from_english_name("UKEnglis"), None);
        assert_eq!(lm.get_language_id_from_english_name(""), None);
    }
}
