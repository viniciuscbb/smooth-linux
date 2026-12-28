//! Android phone panel powered by KDE Connect / GSConnect over Linux session D-Bus.
use crate::state::*;
use crate::ui::*;
use smooth_compose::Align;
use smooth_core::color::{Color, Palette};
use smooth_core::i18n::{percent, tr};
use smooth_core::rect;
use smooth_platform::phone::PhoneDevice;

pub const W: f32 = 416.0;
const PAD: f32 = 18.0;

pub fn battery_color(c: &Palette, dev: &PhoneDevice) -> Color {
    if dev.charging {
        c.good
    } else if let Some(b) = dev.battery {
        if b <= 18 {
            c.bad
        } else if b <= 35 {
            c.warn
        } else {
            c.good
        }
    } else {
        c.dim
    }
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let max = ctx.h - 90.0;
    if st.active_phone().is_none() {
        return (W, 310.0f32.min(max));
    }
    let switcher = if st.phone.devices.len() > 1 { 40.0 } else { 0.0 };
    let h = PAD * 2.0 + 30.0 + 88.0 + switcher + 114.0 + 32.0 + 190.0;
    (W, h.min(max))
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);

    // Header row
    let mut head = a.cut_top(28.0);
    ui.icon_button(head.cut_right(28.0), g::REFRESH, tr("Refresh"), Act::PhoneRefresh);
    if let Some(backend) = st.phone.backend {
        let label = backend.name();
        let bw = ui.p.measure(label, 11.5, 600) + 18.0;
        let pill = head.cut_right(bw).center(bw, 22.0);
        ui.p.fill(pill, 11.0, c.card);
        ui.center(label, pill, 11.5, 600, c.dim);
        head.cut_right(6.0);
    }
    ui.text(tr("Phone"), head, 16.0, 600, c.text);
    a.cut_top(10.0);

    let Some(dev) = st.active_phone().cloned() else {
        // Polished empty / onboarding state when neither KDE Connect nor GSConnect is paired.
        let card = a.cut_top(182.0);
        ui.card(card);
        let mut inner = card.inset(18.0, 18.0);
        let badge = inner.cut_top(50.0).center(48.0, 48.0);
        ui.p.fill(badge, 15.0, c.accent.alpha(0.16));
        ui.p.icon(g::PHONE, badge, 22.0, c.accent);
        inner.cut_top(10.0);
        ui.center(tr("No phone connected"), inner.cut_top(22.0), 14.5, 600, c.text);
        inner.cut_top(4.0);
        ui.p.text(
            tr("Install KDE Connect or GSConnect and pair your Android device on the same Wi-Fi"),
            inner,
            smooth_compose::TextStyle { size: 12.2, weight: 400, align: Align::Center, color: c.dim, wrap: true },
        );
        a.cut_top(12.0);
        let cols = a.cut_top(38.0).columns(2, 8.0);
        ui.button(cols[0], Some(g::PHONE), tr("Open KDE Connect"), Kind::Primary, Act::PhoneOpenApp);
        ui.button(cols[1], Some(g::REFRESH), tr("Refresh"), Kind::Normal, Act::PhoneRefresh);
        return;
    };

    // Hero device card with subtle status-tinted wash & battery ring gauge
    let hero = a.cut_top(80.0);
    let wash = if dev.reachable { c.accent } else { c.dim };
    ui.p.fill_gradient(hero, 18.0, &[(0.0, wash.alpha(0.20)), (1.0, c.card)], true);
    let mut hr = hero.inset(14.0, 12.0);
    let icon_box = hr.cut_left(48.0).center(46.0, 46.0);
    ui.p.fill(icon_box, 14.0, if dev.reachable { c.accent.alpha(0.22) } else { c.track });
    ui.p.icon(g::PHONE, icon_box, 22.0, if dev.reachable { c.accent } else { c.dim });
    ui.p.circle(
        icon_box.right() - 5.0,
        icon_box.bottom() - 5.0,
        4.5,
        if dev.reachable { c.good } else { c.faint },
    );
    hr.cut_left(14.0);

    // Right: circular battery gauge + percentage
    if let Some(pct) = dev.battery {
        let gauge = hr.cut_right(54.0);
        let col = battery_color(&c, &dev);
        ui.p.ring(gauge.cx(), gauge.cy(), 21.0, 3.8, pct as f32 / 100.0, col, c.track);
        if dev.charging {
            ui.p.icon(g::BOLT, rect(gauge.x, gauge.cy() - 14.0, gauge.w, 12.0), 9.5, col);
            ui.center(&percent(pct), rect(gauge.x, gauge.cy() - 2.0, gauge.w, 16.0), 11.0, 600, c.text);
        } else {
            ui.center(&percent(pct), gauge, 12.0, 600, c.text);
        }
        hr.cut_right(8.0);
    }

    ui.text(&dev.name, rect(hr.x, hr.y + 7.0, hr.w, 22.0), 15.5, 600, c.text);
    let status = if !dev.reachable {
        tr("Offline").to_string()
    } else if dev.charging {
        format!("{} · {}", tr("Connected"), tr("Charging"))
    } else {
        tr("Connected").to_string()
    };
    ui.text(&status, rect(hr.x, hr.y + 30.0, hr.w, 18.0), 12.0, 400, if dev.reachable { c.dim } else { c.faint });
    a.cut_top(10.0);

    // Device switcher strip when multiple paired devices exist
    if st.phone.devices.len() > 1 {
        let items: Vec<_> = st
            .phone
            .devices
            .iter()
            .take(3)
            .map(|d| (d.name.clone(), d.id == dev.id, Act::PhoneSelect(d.id.clone())))
            .collect();
        ui.segments(a.cut_top(32.0), &items);
        a.cut_top(10.0);
    }

    // 2×2 tactile quick-action cards (plenty of breathing room for all languages)
    let actions: [(char, &str, Act); 4] = [
        (g::RING, tr("Ring"), Act::PhoneRing(dev.id.clone())),
        (g::PASTE, tr("Clipboard"), Act::PhoneClipboard(dev.id.clone())),
        (g::SEND, tr("Send file"), Act::PhoneSendFile(dev.id.clone())),
        (g::BELL, tr("Ping"), Act::PhonePing(dev.id.clone())),
    ];
    for row_items in actions.chunks(2) {
        let cols = a.cut_top(48.0).columns(2, 8.0);
        for (r, (glyph, label, act)) in cols.into_iter().zip(row_items.iter()) {
            ui.p.fill(r, 14.0, if dev.reachable { c.card } else { c.well });
            let fg = if dev.reachable { c.text } else { c.faint };
            let ic = if dev.reachable { c.accent } else { c.faint };
            let mut inner = r.inset(12.0, 0.0);
            ui.p.icon(*glyph, inner.cut_left(22.0), 16.0, ic);
            inner.cut_left(8.0);
            ui.text(label, inner, 12.5, 600, fg);
            if dev.reachable {
                ui.spot(r, label, 14.0, act.clone());
            }
        }
        a.cut_top(8.0);
    }
    a.cut_top(4.0);

    // Notifications header
    let notes: Vec<_> = st.phone.notes.iter().filter(|n| n.device_id == dev.id).collect();
    let nh = a.cut_top(24.0);
    let heading = if notes.is_empty() {
        tr("Phone notifications").to_string()
    } else {
        format!("{}  {}", tr("Phone notifications"), notes.len())
    };
    ui.text(&heading, nh.inset(2.0, 0.0), 12.5, 600, c.dim);
    a.cut_top(6.0);

    if notes.is_empty() {
        ui.empty(a, g::BELL, tr("No notifications"), tr("Enjoy the quiet"));
    } else {
        let total = notes_height(st, &dev.id);
        ui.out.body = Some((a, total));
    }
}

fn notes_height(st: &State, dev_id: &str) -> f32 {
    st.phone
        .notes
        .iter()
        .filter(|n| n.device_id == dev_id)
        .map(|n| {
            let replying = st.phone_reply.as_ref().is_some_and(|(d, r)| d == &n.device_id && n.reply_id.as_deref() == Some(r.as_str()));
            if replying { 116.0 } else { 70.0 }
        })
        .sum::<f32>()
        + 6.0
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let Some(dev) = st.active_phone() else { return };
    let mut a = ui.p.area();
    for n in st.phone.notes.iter().filter(|n| n.device_id == dev.id) {
        let replying = st
            .phone_reply
            .as_ref()
            .is_some_and(|(d, r)| d == &n.device_id && n.reply_id.as_deref() == Some(r.as_str()));
        let card_h = if replying { 110.0 } else { 64.0 };
        let card = a.cut_top(card_h + 6.0).inset(0.0, 3.0);
        ui.p.fill(card, 14.0, c.card);
        let mut inner = card.inset(12.0, 9.0);
        let mut top = inner.cut_top(20.0);
        if n.clearable {
            ui.icon_button(top.cut_right(22.0), g::CLOSE, tr("Dismiss"), Act::PhoneDismiss(n.device_id.clone(), n.id.clone()));
        }
        if let Some(rid) = &n.reply_id {
            let label = tr("Reply");
            let rw = ui.p.measure(label, 11.5, 600).ceil() + 20.0;
            let pill = top.cut_right(rw).center(rw, 22.0);
            ui.p.fill(pill, 11.0, if replying { c.accent } else { c.track });
            ui.center(label, pill, 11.5, 600, if replying { c.on_accent } else { c.text });
            ui.spot(pill, label, 11.0, Act::PhoneReplyStart(n.device_id.clone(), rid.clone()));
            top.cut_right(6.0);
        }
        let header = if n.title.is_empty() { n.app.as_str() } else { n.title.as_str() };
        ui.text(header, top, 13.0, 600, c.text);
        let msg_area = inner.cut_top(28.0);
        let sub = if n.text.is_empty() {
            n.app.clone()
        } else if !n.app.is_empty() && !n.title.is_empty() {
            format!("{} · {}", n.app, n.text.replace('\n', " "))
        } else {
            n.text.replace('\n', " ")
        };
        ui.p.text(
            &sub,
            msg_area,
            smooth_compose::TextStyle { size: 11.8, weight: 400, align: Align::Left, color: c.dim, wrap: true },
        );

        if replying {
            inner.cut_top(6.0);
            let mut row = inner.cut_top(34.0);
            let send_w = 36.0;
            let send_btn = row.cut_right(send_w);
            row.cut_right(6.0);
            ui.field(row, Field::PhoneReply, tr("Write a reply…"), None, 12.5);
            ui.button(send_btn, Some(g::SEND), "", Kind::Primary, Act::Submit(Field::PhoneReply)).label = tr("Send").into();
        }
    }
}
