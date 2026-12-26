//! The languages that come after English and Spanish, from Ganbaru.

/// A language that the app does not have yet.
pub struct Planned {
    /// Its name in English.
    pub name: &'static str,
    /// Its own name.
    pub own_name: &'static str,
    /// "Coming soon" in the language itself. Marks keep the direction of right-to-left text.
    pub notice: &'static str,
}

/// Those languages, by their name in English.
pub static PLANNED: &[Planned] = &[
    Planned {
        name: "Arabic",
        own_name: "العربية",
        notice: "\u{2067}قريبًا. أعتذر عن الإزعاج.\u{2069}",
    },
    Planned {
        name: "Bengali",
        own_name: "বাংলা",
        notice: "শীঘ্রই আসছে। অসুবিধার জন্য আমি দুঃখিত।",
    },
    Planned {
        name: "Catalan",
        own_name: "Català",
        notice: "Aviat disponible. Disculpeu les molèsties.",
    },
    Planned {
        name: "Chinese (Simplified)",
        own_name: "简体中文",
        notice: "即将推出。给您带来不便，敬请谅解。",
    },
    Planned {
        name: "Chinese (Traditional)",
        own_name: "繁體中文",
        notice: "即將推出。造成不便，敬請見諒。",
    },
    Planned {
        name: "Czech",
        own_name: "Čeština",
        notice: "Již brzy. Omlouvám se za nepříjemnosti.",
    },
    Planned {
        name: "Dutch",
        own_name: "Nederlands",
        notice: "Binnenkort beschikbaar. Mijn excuses voor het ongemak.",
    },
    Planned {
        name: "Filipino",
        own_name: "Filipino",
        notice: "Malapit na. Paumanhin sa abala.",
    },
    Planned {
        name: "French",
        own_name: "Français",
        notice: "Bientôt disponible. Veuillez m’excuser pour la gêne occasionnée.",
    },
    Planned {
        name: "German",
        own_name: "Deutsch",
        notice: "Demnächst verfügbar. Ich bitte die Unannehmlichkeiten zu entschuldigen.",
    },
    Planned {
        name: "Greek",
        own_name: "Ελληνικά",
        notice: "Έρχεται σύντομα. Ζητώ συγγνώμη για την ταλαιπωρία.",
    },
    Planned {
        name: "Hebrew",
        own_name: "עברית",
        notice: "\u{2067}בקרוב. סליחה על אי הנוחות.\u{2069}",
    },
    Planned {
        name: "Hindi",
        own_name: "हिन्दी",
        notice: "जल्द ही आ रही है। असुविधा के लिए मुझे खेद है।",
    },
    Planned {
        name: "Hungarian",
        own_name: "Magyar",
        notice: "Hamarosan. Elnézést kérek a kellemetlenségért.",
    },
    Planned {
        name: "Indonesian",
        own_name: "Bahasa Indonesia",
        notice: "Segera hadir. Mohon maaf atas ketidaknyamanannya.",
    },
    Planned {
        name: "Italian",
        own_name: "Italiano",
        notice: "Presto disponibile. Mi scuso per il disagio.",
    },
    Planned {
        name: "Japanese",
        own_name: "日本語",
        notice: "近日対応予定です。ご不便をおかけして申し訳ありません。",
    },
    Planned {
        name: "Korean",
        own_name: "한국어",
        notice: "곧 지원될 예정입니다. 불편을 드려 죄송합니다.",
    },
    Planned {
        name: "Malay",
        own_name: "Bahasa Melayu",
        notice: "Akan datang. Saya mohon maaf atas kesulitan ini.",
    },
    Planned {
        name: "Persian",
        own_name: "فارسی",
        notice: "\u{2067}به‌زودی. بابت این ناراحتی پوزش می‌خواهم.\u{2069}",
    },
    Planned {
        name: "Polish",
        own_name: "Polski",
        notice: "Już wkrótce. Przepraszam za niedogodności.",
    },
    Planned {
        name: "Portuguese (Brazil)",
        own_name: "Português (Brasil)",
        notice: "Em breve. Peço desculpas pelo inconveniente.",
    },
    Planned {
        name: "Portuguese (Portugal)",
        own_name: "Português (Portugal)",
        notice: "Brevemente. Peço desculpa pelo incómodo.",
    },
    Planned {
        name: "Romanian",
        own_name: "Română",
        notice: "În curând. Îmi cer scuze pentru inconvenient.",
    },
    Planned {
        name: "Russian",
        own_name: "Русский",
        notice: "Скоро появится. Приношу извинения за неудобства.",
    },
    Planned {
        name: "Swedish",
        own_name: "Svenska",
        notice: "Kommer snart. Jag ber om ursäkt för besväret.",
    },
    Planned {
        name: "Tamil",
        own_name: "தமிழ்",
        notice: "விரைவில் வருகிறது. சிரமத்திற்கு வருந்துகிறேன்.",
    },
    Planned {
        name: "Thai",
        own_name: "ไทย",
        notice: "เร็ว ๆ นี้ ขออภัยในความไม่สะดวก",
    },
    Planned {
        name: "Turkish",
        own_name: "Türkçe",
        notice: "Çok yakında. Verdiğim rahatsızlık için özür dilerim.",
    },
    Planned {
        name: "Ukrainian",
        own_name: "Українська",
        notice: "Незабаром. Перепрошую за незручності.",
    },
    Planned {
        name: "Urdu",
        own_name: "اردو",
        notice: "\u{2067}جلد آ رہی ہے۔ زحمت کے لیے معذرت خواہ ہوں۔\u{2069}",
    },
    Planned {
        name: "Vietnamese",
        own_name: "Tiếng Việt",
        notice: "Sắp ra mắt. Xin lỗi vì sự bất tiện này.",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_planned_languages_are_in_order() {
        assert!(PLANNED.is_sorted_by(|first, second| first.name < second.name));
    }
}
