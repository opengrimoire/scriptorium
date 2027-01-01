//! The texts of the interface, in English and Spanish, side by side so that none can be missing.

use crate::figures::{MISSING, amount};
use gpui::{App, Global};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use scriptorium_protocol::{
    Blocked, CellState, FailureKind, Finding, Localized, Quarter, ReportState, Rule, RunState,
    ScriptState, StopReason, Wait,
};
use serde::{Deserialize, Serialize};

/// A language of the interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    /// English.
    En,
    /// Spanish.
    Es,
}

impl Global for Language {}

impl Language {
    /// All the languages of the app.
    pub const ALL: [Self; 2] = [Self::En, Self::Es];

    /// The language of the system, or English.
    pub fn of_system() -> Self {
        sys_locale::get_locale().map_or(Self::En, |name| Self::of_locale(&name))
    }

    /// The language of a name such as `es-MX` or `es_MX.UTF-8`, or English.
    fn of_locale(name: &str) -> Self {
        match name.split(['-', '_', '.']).next() {
            Some(base) if base.eq_ignore_ascii_case("es") => Self::Es,
            _ => Self::En,
        }
    }

    /// Its name in English, and its own name.
    pub fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::En => ("English", "English"),
            Self::Es => ("Spanish", "Español"),
        }
    }

    /// The texts.
    pub fn texts(self) -> &'static Texts {
        match self {
            Self::En => &EN,
            Self::Es => &ES,
        }
    }

    /// A text of the collector.
    pub fn of(self, text: &Localized) -> String {
        match self {
            Self::En => text.en.clone(),
            Self::Es => text.es.clone(),
        }
    }

    /// A day, such as `28 Jan 2027`.
    pub fn day(self, day: Date) -> String {
        const EN: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        const ES: [&str; 12] = [
            "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
        ];
        let names = match self {
            Self::En => EN,
            Self::Es => ES,
        };
        let month = usize::try_from(day.month() - 1)
            .ok()
            .and_then(|month| names.get(month))
            .unwrap_or(&"");
        format!("{} {month} {}", day.day(), day.year())
    }

    /// A moment on the clock of the person, such as `28 Jan 2027, 16:05`.
    pub fn moment(self, moment: Timestamp) -> String {
        let local = moment.to_zoned(TimeZone::system());
        format!("{}, {}", self.day(local.date()), local.strftime("%H:%M"))
    }

    /// A length of time in two units at most, such as `1 h 05 min`.
    pub fn duration(self, seconds: f64) -> String {
        const MINUTE: u64 = 60;
        const HOUR: u64 = 60 * MINUTE;
        const DAY: u64 = 24 * HOUR;
        if seconds < 10.0 {
            let text = format!("{seconds:.1}");
            let text = text.strip_suffix(".0").unwrap_or(&text);
            return format!("{text} s");
        }
        // The number is positive and small enough.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let seconds = seconds.round() as u64;
        match seconds {
            0..MINUTE => format!("{seconds} s"),
            MINUTE..HOUR if seconds < 10 * MINUTE && !seconds.is_multiple_of(MINUTE) => {
                format!("{} min {:02} s", seconds / MINUTE, seconds % MINUTE)
            }
            MINUTE..HOUR => format!("{} min", seconds / MINUTE),
            HOUR..DAY => format!("{} h {:02} min", seconds / HOUR, seconds % HOUR / MINUTE),
            _ => format!("{} d {:02} h", seconds / DAY, seconds % DAY / HOUR),
        }
    }

    /// A random wait, such as `30 – 60 s`. `times` is how many of them come together.
    pub fn range(self, wait: Wait, times: u32) -> String {
        const MINUTE: f64 = 60.0;
        /// From here on, whole minutes read better than seconds.
        const LONG: f64 = 5.0 * MINUTE;
        let from = wait.from.as_f64() * f64::from(times);
        let to = wait.to.as_f64() * f64::from(times);
        if from >= LONG && from % MINUTE == 0.0 && to % MINUTE == 0.0 {
            both_ends(from / MINUTE, to / MINUTE, "min")
        } else {
            both_ends(from, to, "s")
        }
    }

    /// A count with its noun.
    pub fn count(self, count: u64, noun: &Noun) -> String {
        let words = match self {
            Self::En => &noun.en,
            Self::Es => &noun.es,
        };
        format!("{} {}", group(count), words[usize::from(count != 1)])
    }

    /// What the checks of a report gave, such as `Does not agree: 2 of 68` or `Checked (66), 2 changes`. A change is
    /// a number that an earlier report states with another value.
    pub fn checks(self, passed: u32, failed: u32, changed: u32) -> String {
        let texts = self.texts();
        if failed > 0 {
            let all = u64::from(passed) + u64::from(failed) + u64::from(changed);
            return format!("{}: {failed} {} {}", texts.disagrees, texts.of, group(all));
        }
        let checked = format!("{} ({})", texts.checked, group(u64::from(passed)));
        if changed == 0 {
            return checked;
        }
        format!("{checked}, {}", self.count(u64::from(changed), &CHANGES))
    }

    /// How many are left, such as `3 left`.
    pub fn left(self, count: u64) -> String {
        let number = group(count);
        match self {
            Self::En => format!("{number} left"),
            Self::Es if count == 1 => format!("falta {number}"),
            Self::Es => format!("faltan {number}"),
        }
    }
}

/// Two numbers with one unit, or only one if they are the same.
fn both_ends(from: f64, to: f64, unit: &str) -> String {
    if to > from {
        format!("{from} – {to} {unit}")
    } else {
        format!("{from} {unit}")
    }
}

/// A noun for one and for several.
pub struct Noun {
    en: [&'static str; 2],
    es: [&'static str; 2],
}

pub const REPORTS: Noun = Noun {
    en: ["report", "reports"],
    es: ["reporte", "reportes"],
};
pub const REQUESTS: Noun = Noun {
    en: ["request", "requests"],
    es: ["solicitud", "solicitudes"],
};
pub const COMPANIES: Noun = Noun {
    en: ["company", "companies"],
    es: ["empresa", "empresas"],
};
pub const FILES: Noun = Noun {
    en: ["file", "files"],
    es: ["archivo", "archivos"],
};
pub const CHANGES: Noun = Noun {
    en: ["change", "changes"],
    es: ["cambio", "cambios"],
};
pub const MONTHS: Noun = Noun {
    en: ["month", "months"],
    es: ["mes", "meses"],
};
pub const QUARTERS: Noun = Noun {
    en: ["quarter", "quarters"],
    es: ["trimestre", "trimestres"],
};

/// A number with commas, as in the United States and Mexico.
pub fn group(number: u64) -> String {
    group_digits(&number.to_string())
}

/// Commas between the groups of three digits.
pub fn group_digits(digits: &str) -> String {
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// A size, such as `1.4 GB`.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    // A size on a screen needs no more precision than this.
    #[allow(clippy::cast_precision_loss)]
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 999.5 && unit + 1 < UNITS.len() {
        size /= 1000.0;
        unit += 1;
    }
    if unit == 0 || size >= 9.95 {
        format!("{size:.0} {}", UNITS[unit])
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}

macro_rules! texts {
    ($($name:ident: $en:literal, $es:literal;)*) => {
        /// All the texts of a language.
        pub struct Texts { $(pub $name: &'static str,)* }
        static EN: Texts = Texts { $($name: $en,)* };
        static ES: Texts = Texts { $($name: $es,)* };
    };
}

texts! {
    // Navigation and window.
    map: "Map", "Mapa";
    dashboard: "Dashboard", "Tablero";
    pipelines: "Pipelines", "Procesos";
    runs: "Runs", "Ejecuciones";
    data: "Data", "Datos";
    minimize: "Minimize", "Minimizar";
    maximize: "Maximize", "Maximizar";
    restore: "Restore", "Restaurar";
    close: "Close", "Cerrar";
    close_app: "Close the app?", "¿Cerrar la app?";
    stay: "Stay", "Quedarse";
    // Names of keys.
    escape_key: "Esc", "Esc";
    enter_key: "Enter", "Enter";
    help: "Explanation", "Explicación";
    // Settings.
    settings: "Settings", "Ajustes";
    appearance: "Appearance", "Apariencia";
    theme: "Theme", "Tema";
    app_theme: "App theme", "Tema de la app";
    of_system: "System", "Sistema";
    light: "Light", "Claro";
    dark: "Dark", "Oscuro";
    zoom: "Zoom", "Zoom";
    app_zoom: "App zoom", "Zoom de la app";
    text: "Text", "Texto";
    font: "Font family", "Fuente";
    font_help: "Resolves through system or installed fonts", "Usa fuentes del sistema o instaladas";
    serif: "Serif", "Con serifas";
    mono: "Monospace", "Monoespaciada";
    text_size: "Text size", "Tamaño del texto";
    text_size_help: "Multiplies the base text size across the app", "Multiplica el tamaño base del texto en la app";
    language: "Language", "Idioma";
    language_help: "Choose the app language.", "Elige el idioma de la aplicación.";
    system_language: "System language", "Idioma del sistema";
    reset: "Reset", "Restablecer";
    shortcut: "Shortcut:", "Atajo:";
    shortcuts: "Shortcuts:", "Atajos:";
    // Places and connection.
    here: "This computer", "Este equipo";
    practice: "Practice", "Práctica";
    practice_help: "Invented data on that computer, with its own folder. Nothing goes to the internet.", "Datos inventados en esa computadora, con su propia carpeta. Nada sale a internet.";
    connecting: "Connecting", "Conectando";
    disconnected: "Disconnected", "Sin conexión";
    disconnected_help: "The app tries again by itself. A run without reviews continues on the other computer.", "La aplicación lo intenta de nuevo sola. Una ejecución sin revisiones continúa en la otra computadora.";
    connect_now: "Try now", "Intentar ahora";
    other_version: "The collector has another version. Install both programs again.", "El recolector tiene otra versión. Instala los dos programas de nuevo.";
    unknown_host: "This name cannot be used.", "Este nombre no se puede usar.";
    // States of the data.
    available: "Available", "Disponible";
    available_help: "The source has it, and we do not.", "La fuente lo tiene y nosotros no.";
    saved: "Saved", "Guardado";
    saved_help: "The original file is here, unchanged.", "El archivo original está aquí, sin cambios.";
    read: "Read", "Leído";
    read_help: "A program took its numbers out.", "Un programa extrajo sus números.";
    checked: "Checked", "Revisado";
    checked_help: "Its numbers passed all the checks.", "Sus números pasaron todas las revisiones.";
    disagrees: "Does not agree", "No coincide";
    disagrees_help: "Some of its numbers do not agree with others. The file is as the source has it.", "Algunos de sus números no coinciden con otros. El archivo está como lo tiene la fuente.";
    agrees_with_itself: "Its numbers agree with each other and with the earlier reports here. No second source confirms them.", "Sus números coinciden entre sí y con los reportes anteriores que hay aquí. Ninguna segunda fuente los confirma.";
    changed_since: "Its numbers agree with each other. Some have another value in an earlier report, which is usual when a company states a past period again.", "Sus números coinciden entre sí. Algunos tienen otro valor en un reporte anterior, lo que es usual cuando una empresa vuelve a presentar un periodo pasado.";
    unread: "Its numbers could not be read", "No se pudieron leer sus números";
    not_a_number: "Not a number", "No es un número";
    also_stated: "Also stated as", "También aparece como";
    other_side: "Liabilities and equity", "Pasivo y capital";
    its_lines: "Its lines add up to", "Sus líneas suman";
    start_and_change: "Start plus change", "Inicio más cambio";
    earlier_report: "Earlier report", "Reporte anterior";
    published: "Published", "Publicado";
    published_help: "Everyone can download it.", "Todos lo pueden descargar.";
    absent: "No report", "Sin reporte";
    absent_help: "The source shows none, but it has earlier and later ones.", "La fuente no muestra ninguno, pero tiene anteriores y posteriores.";
    unlisted: "Not listed", "Sin lista";
    unlisted_help: "The source can have reports from these years. Nobody asked for the list yet.", "La fuente puede tener reportes de estos años. Nadie ha pedido la lista todavía.";
    expected: "Expected", "Esperado";
    expected_help: "Not public yet. The date comes from the same report one year earlier.", "Aún no es público. La fecha viene del mismo reporte un año antes.";
    next: "Next", "Siguiente";
    select_available: "Select available", "Elegir disponibles";
    empty_map: "No data yet", "Aún no hay datos";
    map_help: "Click a quarter, or drag over several, to open them. Hold Ctrl or Shift to only select.", "Haz clic en un trimestre, o arrastra sobre varios, para abrirlos. Mantén Ctrl o Shift para solo elegir.";
    // A report.
    report: "Report", "Reporte";
    period_end: "Period end", "Fin del periodo";
    sent: "Sent", "Enviado";
    checksum: "Checksum", "Suma de verificación";
    official: "Official page", "Página oficial";
    save_copy: "Save a copy", "Guardar una copia";
    save_copy_help: "The stored original, compared with its checksum. Do not open a file that you do not trust.", "El original guardado, comparado con su suma de verificación. No abras un archivo en el que no confías.";
    saving: "Saving", "Guardando";
    skipped: "Left out", "Omitido";
    copy_saved: "Saved", "Guardada";
    copy_failed: "Not saved", "No se guardó";
    income: "Income", "Resultados";
    balance: "Balance sheet", "Balance";
    cash_flow: "Cash flow", "Flujo de efectivo";
    other_sections: "More", "Más";
    no_section: "Without a section", "Sin sección";
    no_numbers: "No extracted numbers yet", "Aún no hay números extraídos";
    company_text: "Text of the company", "Texto de la empresa";
    left_empty: "The company left it empty", "La empresa lo dejó vacío";
    text_picture: "Picture, only in the original", "Imagen, solo en el original";
    text_cut: "The rest is in the original", "El resto está en el original";
    earlier: "Earlier quarter", "Trimestre anterior";
    later: "Later quarter", "Trimestre siguiente";
    above: "Company above", "Empresa de arriba";
    below: "Company below", "Empresa de abajo";
    loading: "Loading", "Cargando";
    thousands: "thousands", "miles";
    millions: "millions", "millones";
    // A plan.
    to_download: "To download", "Por descargar";
    already_saved: "Already saved", "Ya guardados";
    requests: "Requests", "Solicitudes";
    time: "Time", "Tiempo";
    time_help: "The waits only. The answers of the server add a little.", "Solo las esperas. Las respuestas del servidor agregan un poco.";
    size: "Size", "Tamaño";
    size_help: "It comes from the reports that are already here.", "Viene de los reportes que ya están aquí.";
    size_room: "A run can use", "Una ejecución puede usar";
    size_unknown: "Too few reports are here to know it.", "Hay muy pocos reportes aquí para saberlo.";
    wait: "Wait", "Espera";
    wait_help: "A random time in this range before each request. The minimum protects the server and cannot be lower.", "Un tiempo al azar en este rango antes de cada solicitud. El mínimo protege al servidor y no puede ser menor.";
    shorter: "Shorter", "Menos";
    longer: "Longer", "Más";
    review: "Review after each report", "Revisar después de cada reporte";
    review_help: "The run waits for you after each report. Without this, it goes to the end alone, and any problem still stops it.", "La ejecución te espera después de cada reporte. Sin esto, llega al final sola, y cualquier problema la detiene.";
    later_versions: "Later versions too", "También las versiones posteriores";
    later_versions_help: "A company can send the same quarter again, for example after the audit. The first version always stays, and each one keeps its date.", "Una empresa puede enviar el mismo trimestre otra vez, por ejemplo después de la auditoría. La primera versión siempre se queda, y cada una conserva su fecha.";
    result: "Result", "Resultado";
    result_good: "Works", "Funciona";
    result_refusal: "Refusal", "Rechazo";
    result_unexpected: "Unexpected answer", "Respuesta inesperada";
    result_power_cut: "Power cut", "Apagón";
    start: "Start", "Iniciar";
    continue_rest: "Continue", "Continuar";
    cancel: "Cancel", "Cancelar";
    warning: "This is a public server that everybody needs. Too many requests can slow it down, or close our access for good.", "Este es un servidor público que todos necesitan. Demasiadas solicitudes pueden hacerlo lento, o cerrar nuestro acceso para siempre.";
    understood: "I understand, and I want to contact this server", "Entiendo, y quiero contactar a este servidor";
    invented: "Invented source. Nothing goes to the internet.", "Fuente inventada. Nada sale a internet.";
    no_script: "Its script does not exist yet.", "Su programa aún no existe.";
    elsewhere: "Finance Grimoire downloads this source.", "Finance Grimoire descarga esta fuente.";
    busy: "Another run uses this source.", "Otra ejecución usa esta fuente.";
    nothing_to_get: "Everything is already here.", "Todo está aquí.";
    disk_full: "There is not enough free disk space.", "No hay suficiente espacio libre en el disco.";
    may_not_fit: "The disk may not have enough space.", "Puede que no haya suficiente espacio en el disco.";
    paused: "The source refused. A new try is possible after this time.", "La fuente rechazó. Un nuevo intento es posible después de este tiempo.";
    plan_changed: "The data changed. Look at the plan again.", "Los datos cambiaron. Mira el plan de nuevo.";
    // Runs.
    no_runs: "No runs yet", "Aún no hay ejecuciones";
    requesting: "Asking", "Preguntando";
    waiting: "Waiting", "Esperando";
    resting: "Resting", "Descansando";
    refused_waiting: "Refused, waiting", "Rechazado, en espera";
    in_review: "Waiting for your review", "Espera tu revisión";
    finished: "Finished", "Terminada";
    by_person: "Stopped by you", "Detenida por ti";
    refused: "The server refused", "El servidor rechazó";
    unexpected: "Unexpected answer", "Respuesta inesperada";
    connection: "No connection to the source", "Sin conexión con la fuente";
    disk: "Not enough disk space", "Sin espacio en el disco";
    interrupted: "Interrupted", "Interrumpida";
    interrupted_help: "The computer or the program stopped in the middle. Everything saved before is safe.", "La computadora o el programa se detuvo a la mitad. Todo lo guardado antes está a salvo.";
    stop: "Stop", "Detener";
    review_now: "Your review", "Tu revisión";
    accept: "It is good, next", "Está bien, sigue";
    of: "of", "de";
    continued: "Continued", "Continuación";
    started: "Started", "Inicio";
    waited: "Wait", "Espera";
    rested: "Rest", "Descanso";
    asked: "Asked", "Preguntó";
    answered: "Answered", "Respondió";
    accepted: "Accepted", "Aceptada";
    review_asked: "Waits for a review", "Espera una revisión";
    // Pipelines.
    each: "Each", "Cada";
    each_report: "Each report", "Cada reporte";
    waits: "Waits", "Esperas";
    fixed_wait_help: "The same time before each request. The minimum protects the server and cannot be lower.", "El mismo tiempo antes de cada solicitud. El mínimo protege al servidor y no puede ser menor.";
    before_request: "Before each request", "Antes de cada solicitud";
    rest_every: "Rest every", "Descanso cada";
    stops_if: "Stops if", "Se detiene si";
    stop_refused: "The server refuses, or asks for a captcha", "El servidor rechaza, o pide un captcha";
    stop_unexpected: "The answer is not the expected one", "La respuesta no es la esperada";
    stop_connection: "There is no answer", "No hay respuesta";
    stop_disk: "The disk is almost full", "El disco está casi lleno";
    stop_help: "It never tries again by itself. Everything saved stays, and you get a notification.", "Nunca lo intenta de nuevo sola. Todo lo guardado se queda, y recibes una notificación.";
    workload: "Expected time", "Tiempo esperado";
    reports: "Reports", "Reportes";
    reports_available: "Available reports", "Reportes disponibles";
    usual: "Usual", "Usual";
    range: "Range", "Rango";
    working: "Working", "Funciona";
    planned: "Planned", "Planeado";
    in_grimoire: "In Finance Grimoire", "En Finance Grimoire";
    broken: "Broken", "Roto";
    retired: "Retired", "Retirado";
    this_computer_step: "On our computer", "En nuestra computadora";
    // The drawings of the steps.
    number: "Number", "Número";
    unit: "Unit", "Unidad";
    period: "Period", "Periodo";
    place: "Place", "Lugar";
    ours: "Ours", "Nuestro";
    // Dashboard.
    coverage: "Quarters", "Trimestres";
    next_reports: "Next reports", "Próximos reportes";
    storage: "Storage", "Almacenamiento";
    free: "Free", "Libre";
    sources: "Sources", "Fuentes";
    script_name: "Script", "Programa";
    last_request: "Last request", "Última solicitud";
    refusals: "Refusals", "Rechazos";
    never: "Never", "Nunca";
    late: "Late", "Atrasado";
    // Problems.
    half_written: "Half-written files stay in the folder. They do not count as saved.", "Hay archivos a medio escribir en la carpeta. No cuentan como guardados.";
    unreadable: "Some data cannot be read", "Algunos datos no se pueden leer";
    not_found: "It is not there anymore.", "Ya no está ahí.";
    damaged: "The stored file is damaged or has an unknown form.", "El archivo guardado está dañado o tiene una forma desconocida.";
    not_possible: "This cannot start now.", "Esto no puede iniciar ahora.";
    failed: "It did not work.", "No funcionó.";
}

impl Texts {
    /// The name of a state of the map, and its meaning.
    pub fn cell(&self, state: CellState) -> (&'static str, &'static str) {
        match state {
            CellState::Report(ReportState::Available) => (self.available, self.available_help),
            CellState::Report(ReportState::Saved) => (self.saved, self.saved_help),
            CellState::Report(ReportState::Read) => (self.read, self.read_help),
            CellState::Report(ReportState::Checked) => (self.checked, self.checked_help),
            CellState::Report(ReportState::Published) => (self.published, self.published_help),
            CellState::Failed => (self.disagrees, self.disagrees_help),
            CellState::Absent => (self.absent, self.absent_help),
            CellState::Expected => (self.expected, self.expected_help),
            CellState::Unlisted => (self.unlisted, self.unlisted_help),
        }
    }

    /// What a number does not agree with. `earlier` is the quarter of the earlier report.
    pub fn finding(&self, finding: &Finding, earlier: Option<Quarter>) -> String {
        let name = match finding.rule {
            Rule::Number => return self.not_a_number.to_owned(),
            Rule::Repeated => self.also_stated.to_owned(),
            Rule::Balance => self.other_side.to_owned(),
            Rule::Sum => self.its_lines.to_owned(),
            Rule::Change => self.start_and_change.to_owned(),
            Rule::Earlier => match earlier {
                Some(quarter) => format!("{} {quarter}", self.earlier_report),
                None => self.earlier_report.to_owned(),
            },
        };
        let number = finding.expected.as_deref().map_or_else(
            || MISSING.to_owned(),
            |number| amount(number, Some(&finding.unit)),
        );
        format!("{name}: {number}")
    }

    /// Why a run cannot start.
    pub fn blocked(&self, blocked: Blocked) -> &'static str {
        match blocked {
            Blocked::NoScript => self.no_script,
            Blocked::Elsewhere => self.elsewhere,
            Blocked::Busy => self.busy,
            Blocked::NothingToGet => self.nothing_to_get,
            Blocked::DiskFull => self.disk_full,
            Blocked::Refused { .. } => self.paused,
        }
    }

    /// The state of a run.
    pub fn run(&self, state: &RunState) -> &'static str {
        match state {
            RunState::Requesting => self.requesting,
            RunState::Waiting { .. } => self.waiting,
            RunState::Resting { .. } => self.resting,
            RunState::Refused { .. } => self.refused_waiting,
            RunState::Review => self.in_review,
            RunState::Stopped { reason } => self.stop_reason(*reason),
            RunState::Finished => self.finished,
        }
    }

    /// Why a run stopped.
    pub fn stop_reason(&self, reason: StopReason) -> &'static str {
        match reason {
            StopReason::Person => self.by_person,
            StopReason::Refused => self.refused,
            StopReason::Unexpected => self.unexpected,
            StopReason::Connection => self.connection,
            StopReason::Disk => self.disk,
            StopReason::Interrupted => self.interrupted,
        }
    }

    /// The state of a script.
    pub fn script(&self, state: ScriptState) -> &'static str {
        match state {
            ScriptState::Working => self.working,
            ScriptState::Elsewhere => self.in_grimoire,
            ScriptState::Planned => self.planned,
            ScriptState::Broken => self.broken,
            ScriptState::Retired => self.retired,
        }
    }

    /// Why a question has no answer.
    pub fn failure(&self, kind: FailureKind) -> &'static str {
        match kind {
            FailureKind::NotFound => self.not_found,
            FailureKind::Damaged => self.damaged,
            FailureKind::Blocked => self.not_possible,
            FailureKind::PlanChanged => self.plan_changed,
            FailureKind::Unknown | FailureKind::Internal => self.failed,
        }
    }
}

/// The language now.
pub fn language(cx: &App) -> Language {
    *cx.global::<Language>()
}

/// The texts now.
pub fn texts(cx: &App) -> &'static Texts {
    language(cx).texts()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use scriptorium_protocol::{Period, Seconds};

    use super::*;

    #[test]
    fn a_finding_says_what_the_number_does_not_agree_with() {
        let mut finding = Finding {
            rule: Rule::Sum,
            tag: "Assets".to_owned(),
            period: Period {
                end: jiff::civil::date(2025, 3, 31),
                start: None,
            },
            unit: "MXN".to_owned(),
            stated: "-3000".to_owned(),
            expected: Some("-2000.5".to_owned()),
            earlier: None,
        };
        let texts = Language::En.texts();
        assert_eq!(
            texts.finding(&finding, None),
            "Its lines add up to: −2,000.5 MXN"
        );
        finding.rule = Rule::Earlier;
        let quarter = "2024-Q4".parse().unwrap();
        assert_eq!(
            texts.finding(&finding, Some(quarter)),
            format!("Earlier report {quarter}: −2,000.5 MXN")
        );
        finding.rule = Rule::Number;
        assert_eq!(texts.finding(&finding, None), "Not a number");
        assert_eq!(Language::En.checks(66, 2, 4), "Does not agree: 2 of 72");
        assert_eq!(Language::En.checks(1066, 0, 1), "Checked (1,066), 1 change");
        assert_eq!(Language::Es.checks(66, 0, 2), "Revisado (66), 2 cambios");
        assert_eq!(Language::Es.checks(68, 0, 0), "Revisado (68)");
    }

    #[test]
    fn a_locale_gives_the_language_of_its_first_part() {
        for name in ["es", "es-MX", "es_ES.UTF-8", "ES"] {
            assert_eq!(Language::of_locale(name), Language::Es);
        }
        for name in ["en-US", "est-EE", "C", ""] {
            assert_eq!(Language::of_locale(name), Language::En);
        }
    }

    #[test]
    fn a_duration_has_two_units_at_most() {
        let cases = [
            (0.125, "0.1 s"),
            (2.0, "2 s"),
            (45.0, "45 s"),
            (120.0, "2 min"),
            (125.0, "2 min 05 s"),
            (1500.0, "25 min"),
            (3900.0, "1 h 05 min"),
            (93_600.0, "1 d 02 h"),
        ];
        for (seconds, text) in cases {
            assert_eq!(Language::En.duration(seconds), text);
        }
    }

    #[test]
    fn a_random_wait_has_one_unit() {
        let wait = |from: u32, to: u32| Wait {
            from: Seconds::whole(from),
            to: Seconds::whole(to),
        };
        assert_eq!(Language::En.range(wait(30, 60), 1), "30 – 60 s");
        assert_eq!(Language::En.range(wait(30, 60), 2), "60 – 120 s");
        assert_eq!(Language::En.range(wait(720, 1080), 1), "12 – 18 min");
        assert_eq!(Language::En.range(wait(5, 5), 1), "5 s");
    }

    #[test]
    fn sizes_and_numbers_are_short() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(1_400_000), "1.4 MB");
        assert_eq!(size(999_999), "1.0 MB");
        assert_eq!(size(22_000_000_000), "22 GB");
        assert_eq!(group(1_394), "1,394");
        assert_eq!(group(100), "100");
        assert_eq!(group(1_234_567), "1,234,567");
    }

    #[test]
    fn dates_and_counts_follow_the_language() {
        assert_eq!(Language::Es.day(date(2027, 1, 28)), "28 ene 2027");
        assert_eq!(Language::En.count(1, &REPORTS), "1 report");
        assert_eq!(Language::Es.count(1_200, &REPORTS), "1,200 reportes");
    }
}
