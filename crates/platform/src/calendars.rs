//! Days in other calendars (Persian, Islamic, Hebrew, Chinese/Korean/Vietnamese lunar) via
//! the system's `libicui18n` shared library loaded lazily on demand.
use smooth_core::calendars::{locale, vietnamese, Day};
use smooth_core::config::Calendar;
use smooth_core::date::Date;
use smooth_core::i18n;
use std::cell::RefCell;
use std::ffi::{c_void, CString};
use std::rc::Rc;
use std::sync::OnceLock;

type Handle = *mut c_void;
type Open = unsafe extern "C" fn(i32, i32, *const i8, *const u16, i32, *const u16, i32, *mut i32) -> Handle;
type Format = unsafe extern "C" fn(Handle, f64, *mut u16, i32, *mut c_void, *mut i32) -> i32;
type OpenWays = unsafe extern "C" fn(*const i8, *mut i32) -> Handle;
type BestWay = unsafe extern "C" fn(Handle, *const u16, i32, *mut u16, i32, *mut i32) -> i32;
type Close = unsafe extern "C" fn(Handle);

struct Icu {
    open: Open,
    format: Format,
    open_ways: OpenWays,
    best_way: BestWay,
    close_ways: Close,
}

unsafe fn find_sym(lib: *mut c_void, base: &str, ver: Option<u32>) -> Option<*mut c_void> {
    let mut names = vec![];
    if let Some(v) = ver {
        names.push(format!("{base}_{v}"));
    }
    names.push(base.to_string());
    for name in names {
        let Ok(c) = CString::new(name) else { continue };
        let p = libc::dlsym(lib, c.as_ptr());
        if !p.is_null() {
            return Some(p);
        }
    }
    None
}

fn icu() -> Option<&'static Icu> {
    static ICU: OnceLock<Option<Icu>> = OnceLock::new();
    let load = || unsafe {
        let mut candidates: Vec<(String, Option<u32>)> = (66u32..=78).rev().map(|v| (format!("libicui18n.so.{v}"), Some(v))).collect();
        candidates.push(("libicui18n.so".into(), None));
        for (soname, ver) in candidates {
            let Ok(c) = CString::new(soname) else { continue };
            let lib = libc::dlopen(c.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
            if lib.is_null() {
                continue;
            }
            let Some(open) = find_sym(lib, "udat_open", ver) else { continue };
            let Some(format) = find_sym(lib, "udat_format", ver) else { continue };
            let Some(open_ways) = find_sym(lib, "udatpg_open", ver) else { continue };
            let Some(best_way) = find_sym(lib, "udatpg_getBestPattern", ver) else { continue };
            let Some(close_ways) = find_sym(lib, "udatpg_close", ver) else { continue };
            return Some(Icu {
                open: std::mem::transmute::<*mut c_void, Open>(open),
                format: std::mem::transmute::<*mut c_void, Format>(format),
                open_ways: std::mem::transmute::<*mut c_void, OpenWays>(open_ways),
                best_way: std::mem::transmute::<*mut c_void, BestWay>(best_way),
                close_ways: std::mem::transmute::<*mut c_void, Close>(close_ways),
            });
        }
        None
    };
    ICU.get_or_init(load).as_ref()
}

fn written(write: impl FnOnce(*mut u16, i32, *mut i32) -> i32) -> Option<String> {
    let (mut b, mut status) = ([0u16; 256], 0);
    let n = write(b.as_mut_ptr(), b.len() as i32, &mut status);
    (status <= 0 && n >= 0).then(|| b.get(..n as usize).map(String::from_utf16_lossy))?
}

struct Writer(&'static Icu, Handle);
impl Writer {
    fn new(locale: &str) -> Option<Self> {
        let icu = icu()?;
        let name = CString::new(locale).ok()?;
        let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        unsafe {
            let mut status = 0;
            let ways = (icu.open_ways)(name.as_ptr(), &mut status);
            if status > 0 || ways.is_null() {
                return None;
            }
            let way = |like: &str| {
                let like = wide(like);
                written(|b, len, status| (icu.best_way)(ways, like.as_ptr(), like.len() as i32, b, len, status))
            };
            let full = if locale.contains("hanidays") { Some("MMMMd".into()) } else { way("MMMMd") };
            let digits = way("yMd");
            (icu.close_ways)(ways);
            let (zone, pattern) = (wide("UTC"), wide(&Day::pattern(&full?, &digits?)));
            const PATTERN: i32 = -2;
            let format = (icu.open)(PATTERN, PATTERN, name.as_ptr(), zone.as_ptr(), zone.len() as i32, pattern.as_ptr(), pattern.len() as i32, &mut status);
            (status <= 0 && !format.is_null()).then_some(Self(icu, format))
        }
    }
    fn day(&self, day: Date) -> Option<Day> {
        let noon = day.at(12 * 60) as f64 * 1000.0;
        let s = written(|b, len, status| unsafe { (self.0.format)(self.1, noon, b, len, std::ptr::null_mut(), status) })?;
        Day::read(&s)
    }
}

struct Known {
    of: Calendar,
    tag: &'static str,
    writer: Option<Writer>,
    days: Vec<(Date, Option<Rc<Day>>)>,
}

/// The day as that calendar has it, in the language in use. `None` if unavailable.
pub fn day(of: Calendar, day: Date) -> Option<Rc<Day>> {
    thread_local!(static KNOWN: RefCell<Vec<Known>> = const { RefCell::new(vec![]) });
    if of == Calendar::Off {
        return None;
    }
    let tag = i18n::tag();
    KNOWN.with_borrow_mut(|all| {
        let i = all.iter().position(|k| k.of == of && k.tag == tag).unwrap_or_else(|| {
            all.push(Known { of, tag, writer: locale(of, tag).and_then(|l| Writer::new(&l)), days: vec![] });
            all.len() - 1
        });
        let known = &mut all[i];
        if let Some((_, d)) = known.days.iter().find(|(d, _)| *d == day) {
            return d.clone();
        }
        if known.days.len() > 200 {
            known.days.clear();
        }
        let found = if of == Calendar::Vietnamese { Some(vietnamese(day)) } else { known.writer.as_ref().and_then(|w| w.day(day)) }.map(Rc::new);
        known.days.push((day, found.clone()));
        found
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_icu_knows_other_calendars() {
        assert_eq!(day(Calendar::Off, Date::new(2026, 5, 14)), None);
        assert_eq!(day(Calendar::Vietnamese, Date::new(2026, 5, 17)).unwrap().full, "1/4");
        if icu().is_some() {
            let on = |of, y, m, d| day(of, Date::new(y, m, d)).map(|d| (*d).clone()).unwrap_or_default();
            let of = on(Calendar::Persian, 2026, 5, 14);
            assert_eq!((of.number.as_str(), of.title.as_str(), of.year.as_str()), ("24", "Ordibehesht", "1405"));
            assert_eq!(on(Calendar::Islamic, 2026, 5, 14).number, "27");
            assert_eq!(on(Calendar::Hebrew, 2026, 5, 14).number, "27");
        }
    }
}
