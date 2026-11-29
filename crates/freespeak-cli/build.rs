//! Gives the Windows executable FreeSpeak's icon (`branding/icon/freespeak.ico`, every size
//! as drawn) and its version information, so Explorer, the taskbar's pinned button, shortcuts,
//! Task Manager and the installer's entries show FreeSpeak's picture and name. RemedyUI's
//! build helper writes the resource file itself (no resource compiler needed) and links it
//! into the `freespeak` executable; other targets get nothing.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let resources = remedy_ui_build::WindowsResources::new()
        .icon("../../branding/icon/freespeak.ico")
        .product_name("FreeSpeak")
        .file_description("FreeSpeak")
        .executable("freespeak")
        .copyright("FreeSpeak contributors, AGPL-3.0-or-later");
    if let Err(e) = resources.compile() {
        panic!("the Windows resources: {e}");
    }
}
