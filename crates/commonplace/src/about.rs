//! What this is, and whom it is after.

use gtk4::gio;
use gtk4::prelude::*;

const LOGO: &[u8] = include_bytes!("../../../logo.svg");

pub fn logo(size: i32) -> gtk4::Image {
    let logo = gtk4::Image::from_gicon(&gio::BytesIcon::new(&LOGO.into()));
    logo.set_pixel_size(size);
    logo
}

pub fn show(parent: &gtk4::ApplicationWindow) {
    let logo = logo(112);
    let line = |text: &str, class: &str| {
        let label = gtk4::Label::builder()
            .label(text)
            .wrap(true)
            .max_width_chars(44)
            .justify(gtk4::Justification::Center)
            .build();
        label.add_css_class(class);
        label
    };
    let name = line("Commonplace", "cp-about-name");
    let version = line(
        &format!("Version {}", commonplace_core::VERSION),
        "cp-about-small",
    );
    let after = line(
        "After Notational Velocity by Zachary Schneirov, nvALT by Brett \
         Terpstra, and nvUltra by Brett Terpstra and Fletcher Penney. \
         An independent project, not affiliated with any of them.",
        "cp-about-text",
    );
    let terms = line(
        "Free software under the GNU GPL, version 3. Set in Source Serif \
         by Frank Grießhammer, under the SIL Open Font License.",
        "cp-about-small",
    );
    let site = gtk4::LinkButton::with_label(
        "https://github.com/VirInvictus/Commonplace",
        "Source and release notes",
    );
    let column = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    column.add_css_class("cp-about");
    for part in [
        logo.upcast_ref::<gtk4::Widget>(),
        name.upcast_ref(),
        version.upcast_ref(),
        after.upcast_ref(),
        terms.upcast_ref(),
        site.upcast_ref(),
    ] {
        column.append(part);
    }
    let window = gtk4::Window::builder()
        .transient_for(parent)
        .modal(true)
        .title("About Commonplace")
        .resizable(false)
        .child(&column)
        .build();
    window.add_css_class("commonplace");
    vir_gtk::widgets::close_on_escape(&window);
    window.present();
    site.grab_focus();
}
