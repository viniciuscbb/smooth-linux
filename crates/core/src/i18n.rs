//! English is the source language; the key is the English text itself.
//! Supports English (`En`), Polish (`Pl`), and Brazilian Portuguese (`Pt`).
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ActiveLang {
    En = 0,
    Pl = 1,
    Pt = 2,
}

static LANG: AtomicU8 = AtomicU8::new(ActiveLang::En as u8);

pub fn set_lang(l: ActiveLang) {
    LANG.store(l as u8, Ordering::Relaxed);
}

pub fn lang() -> ActiveLang {
    match LANG.load(Ordering::Relaxed) {
        1 => ActiveLang::Pl,
        2 => ActiveLang::Pt,
        _ => ActiveLang::En,
    }
}

pub fn set_polish(on: bool) {
    set_lang(if on { ActiveLang::Pl } else { ActiveLang::En });
}

pub fn polish() -> bool {
    lang() == ActiveLang::Pl
}

pub fn uses_comma() -> bool {
    matches!(lang(), ActiveLang::Pl | ActiveLang::Pt)
}

pub fn code() -> &'static str {
    match lang() {
        ActiveLang::En => "en",
        ActiveLang::Pl => "pl",
        ActiveLang::Pt => "pt",
    }
}

fn pl_table() -> &'static HashMap<&'static str, &'static str> {
    static T: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    T.get_or_init(|| include_str!("pl.txt").lines().filter_map(|l| l.split_once(" = ")).collect())
}

fn pt_table() -> &'static HashMap<&'static str, &'static str> {
    static T: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    T.get_or_init(|| include_str!("pt.txt").lines().filter_map(|l| l.split_once(" = ")).collect())
}

pub fn tr(en: &'static str) -> &'static str {
    match lang() {
        ActiveLang::En => en,
        ActiveLang::Pl => pl_table().get(en).copied().unwrap_or(en),
        ActiveLang::Pt => pt_table().get(en).copied().unwrap_or(en),
    }
}

pub fn known(en: &str) -> bool {
    pl_table().contains_key(en)
}

pub fn known_pt(en: &str) -> bool {
    pt_table().contains_key(en)
}

/// `n` of something, with English, Polish, and Portuguese plural forms.
pub fn plural(n: u64, one: &str, many: &str, pl: [&str; 3]) -> String {
    let word = match lang() {
        ActiveLang::Pl => match (n, n % 10, n % 100) {
            (1, ..) => pl[0],
            (_, 2..=4, t) if !(12..=14).contains(&t) => pl[1],
            _ => pl[2],
        },
        ActiveLang::Pt => {
            let key = if n == 1 { one } else { many };
            pt_table().get(key).copied().unwrap_or(key)
        }
        ActiveLang::En => {
            if n == 1 { one } else { many }
        }
    };
    format!("{n} {word}")
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const MONTHS_PL: [&str; 12] = ["stycznia", "lutego", "marca", "kwietnia", "maja", "czerwca", "lipca", "sierpnia", "września", "października", "listopada", "grudnia"];
const MONTHS_PL_NOM: [&str; 12] = ["Styczeń", "Luty", "Marzec", "Kwiecień", "Maj", "Czerwiec", "Lipiec", "Sierpień", "Wrzesień", "Październik", "Listopad", "Grudzień"];
const MONTHS_PT: [&str; 12] = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
const MONTHS_PT_CAP: [&str; 12] = ["Janeiro", "Fevereiro", "Março", "Abril", "Maio", "Junho", "Julho", "Agosto", "Setembro", "Outubro", "Novembro", "Dezembro"];
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const DAYS_PL: [&str; 7] = ["poniedziałek", "wtorek", "środa", "czwartek", "piątek", "sobota", "niedziela"];
const SHORT_PL: [&str; 7] = ["pon.", "wt.", "śr.", "czw.", "pt.", "sob.", "niedz."];
const DAYS_PT: [&str; 7] = ["segunda-feira", "terça-feira", "quarta-feira", "quinta-feira", "sexta-feira", "sábado", "domingo"];
const SHORT_PT: [&str; 7] = ["seg.", "ter.", "qua.", "qui.", "sex.", "sáb.", "dom."];

pub fn weekday(w: usize) -> &'static str {
    match lang() {
        ActiveLang::Pl => DAYS_PL[w % 7],
        ActiveLang::Pt => DAYS_PT[w % 7],
        ActiveLang::En => DAYS[w % 7],
    }
}

pub fn weekday_short(w: usize) -> &'static str {
    match lang() {
        ActiveLang::Pl => SHORT_PL[w % 7],
        ActiveLang::Pt => SHORT_PT[w % 7],
        ActiveLang::En => &DAYS[w % 7][..3],
    }
}

pub fn month(m: u8) -> &'static str {
    let i = (m.max(1) as usize - 1) % 12;
    match lang() {
        ActiveLang::Pl => MONTHS_PL_NOM[i],
        ActiveLang::Pt => MONTHS_PT_CAP[i],
        ActiveLang::En => MONTHS[i],
    }
}

/// Polish and Portuguese names of days are lowercase mid-sentence, capitalised at the start of a line.
pub fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}

/// `Thursday, December 24` / `czwartek, 24 grudnia` / `quinta-feira, 24 de dezembro`.
pub fn long_date(d: crate::date::Date) -> String {
    let i = (d.m.max(1) as usize - 1) % 12;
    match lang() {
        ActiveLang::Pl => format!("{}, {} {}", weekday(d.weekday()), d.d, MONTHS_PL[i]),
        ActiveLang::Pt => format!("{}, {} de {}", weekday(d.weekday()), d.d, MONTHS_PT[i]),
        ActiveLang::En => format!("{}, {} {}", weekday(d.weekday()), MONTHS[i], d.d),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plurals_and_dates() {
        let p = ["plik", "pliki", "plików"];
        let f = |n| plural(n, "file", "files", p);
        set_lang(ActiveLang::En);
        assert_eq!((f(1), f(2)), ("1 file".into(), "2 files".into()));
        set_polish(true);
        assert_eq!((0..7).map(|d| capital(weekday(d))).collect::<String>(), "PoniedziałekWtorekŚrodaCzwartekPiątekSobotaNiedziela");
        assert_eq!([f(1), f(3), f(5), f(12), f(22)], ["1 plik", "3 pliki", "5 plików", "12 plików", "22 pliki"].map(String::from));
        assert_eq!(long_date(crate::date::Date::new(2026, 12, 24)), "czwartek, 24 grudnia");
        set_lang(ActiveLang::Pt);
        assert_eq!((f(1), f(3)), ("1 arquivo".into(), "3 arquivos".into()));
        assert_eq!(long_date(crate::date::Date::new(2026, 12, 24)), "quinta-feira, 24 de dezembro");
        assert_eq!(capital(weekday(3)), "Quinta-feira");
        assert_eq!(tr("Quick settings"), "Configurações rápidas");
        assert!(uses_comma());
        set_polish(false);
        assert_eq!(long_date(crate::date::Date::new(2026, 12, 24)), "Thursday, December 24");
    }
}
