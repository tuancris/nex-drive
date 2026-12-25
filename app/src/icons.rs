//! Icons as SVG, keyed by private-use characters. Made from Fluent UI System Icons (MIT, see assets/icons/LICENSE).
use nex_core::Cat;
use nex_core::model::ext;

pub fn svg(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{E73E}' => include_str!("../../assets/icons/checkmark.svg"),
        '\u{E721}' => include_str!("../../assets/icons/search.svg"),
        '\u{E8B7}' => include_str!("../../assets/icons/folder_arrow_up.svg"),
        '\u{E8F4}' => include_str!("../../assets/icons/folder_add.svg"),
        '\u{E93C}' => include_str!("../../assets/icons/collections.svg"),
        '\u{E8AC}' => include_str!("../../assets/icons/rename.svg"),
        '\u{E74D}' => include_str!("../../assets/icons/delete.svg"),
        '\u{E77B}' => include_str!("../../assets/icons/person.svg"),
        '\u{E710}' => include_str!("../../assets/icons/add.svg"),
        '\u{E713}' => include_str!("../../assets/icons/settings.svg"),
        '\u{F3B1}' => include_str!("../../assets/icons/sign_out.svg"),
        '\u{E7A7}' => include_str!("../../assets/icons/arrow_undo.svg"),
        '\u{E8E5}' => include_str!("../../assets/icons/open.svg"),
        '\u{E8C8}' => include_str!("../../assets/icons/copy.svg"),
        '\u{E896}' => include_str!("../../assets/icons/arrow_download.svg"),
        '\u{E838}' => include_str!("../../assets/icons/folder_open.svg"),
        '\u{E8DE}' => include_str!("../../assets/icons/folder_arrow_right.svg"),
        '\u{E738}' => include_str!("../../assets/icons/subtract_circle.svg"),
        '\u{E735}' => include_str!("../../assets/icons/star.svg"),
        '\u{E734}' => include_str!("../../assets/icons/star_regular.svg"),
        '\u{E946}' => include_str!("../../assets/icons/info.svg"),
        '\u{E783}' => include_str!("../../assets/icons/error_circle.svg"),
        '\u{E895}' => include_str!("../../assets/icons/arrow_sync_circle.svg"),
        '\u{E8AB}' => include_str!("../../assets/icons/cloud_bidirectional.svg"),
        '\u{E72B}' => include_str!("../../assets/icons/arrow_left.svg"),
        '\u{E76C}' => include_str!("../../assets/icons/chevron_right.svg"),
        '\u{E76B}' => include_str!("../../assets/icons/chevron_left.svg"),
        '\u{F0E2}' => include_str!("../../assets/icons/grid.svg"),
        '\u{E8FD}' => include_str!("../../assets/icons/apps_list.svg"),
        '\u{E8CB}' => include_str!("../../assets/icons/text_sort_ascending.svg"),
        '\u{E70D}' => include_str!("../../assets/icons/chevron_down.svg"),
        '\u{E75C}' => include_str!("../../assets/icons/broom.svg"),
        '\u{E769}' => include_str!("../../assets/icons/pause.svg"),
        '\u{E768}' => include_str!("../../assets/icons/play.svg"),
        '\u{E72C}' => include_str!("../../assets/icons/arrow_clockwise.svg"),
        '\u{E711}' => include_str!("../../assets/icons/dismiss.svg"),
        '\u{E8BB}' => include_str!("../../assets/icons/dismiss.svg"),
        '\u{E72E}' => include_str!("../../assets/icons/lock_closed.svg"),
        '\u{E777}' => include_str!("../../assets/icons/arrow_sync_circle.svg"),
        '\u{E930}' => include_str!("../../assets/icons/checkmark_circle.svg"),
        '\u{E71E}' => include_str!("../../assets/icons/zoom_in.svg"),
        '\u{E71F}' => include_str!("../../assets/icons/zoom_out.svg"),
        '\u{E898}' => include_str!("../../assets/icons/upload.svg"),
        '\u{F800}' => include_str!("../../assets/icons/c_image.svg"),
        '\u{F801}' => include_str!("../../assets/icons/c_history.svg"),
        '\u{F802}' => include_str!("../../assets/icons/c_star.svg"),
        '\u{F803}' => include_str!("../../assets/icons/c_settings.svg"),
        '\u{F804}' => include_str!("../../assets/icons/c_video.svg"),
        '\u{F805}' => include_str!("../../assets/icons/c_delete.svg"),
        '\u{F806}' => include_str!("../../assets/icons/c_collections.svg"),
        '\u{F807}' => include_str!("../../assets/icons/c_folder.svg"),
        '\u{F810}' => include_str!("../../assets/icons/f_word.svg"),
        '\u{F811}' => include_str!("../../assets/icons/f_excel.svg"),
        '\u{F812}' => include_str!("../../assets/icons/f_slides.svg"),
        '\u{F813}' => include_str!("../../assets/icons/f_pdf.svg"),
        '\u{F814}' => include_str!("../../assets/icons/f_text.svg"),
        '\u{F815}' => include_str!("../../assets/icons/f_archive.svg"),
        '\u{F816}' => include_str!("../../assets/icons/f_code.svg"),
        '\u{F817}' => include_str!("../../assets/icons/f_audio.svg"),
        '\u{F818}' => include_str!("../../assets/icons/f_app.svg"),
        '\u{F819}' => include_str!("../../assets/icons/f_other.svg"),
        '\u{F81A}' => include_str!("../../assets/icons/a_image_f.svg"),
        '\u{F81B}' => include_str!("../../assets/icons/c_people.svg"),
        '\u{F81C}' => include_str!("../../assets/icons/c_send.svg"),
        '\u{F81D}' => include_str!("../../assets/icons/c_lock.svg"),
        '\u{F81E}' => include_str!("../../assets/icons/a_share_android_f.svg"),
        '\u{F81F}' => include_str!("../../assets/icons/link.svg"),
        _ => return None,
    })
}
pub const PEOPLE: char = '\u{F81B}';
/// A share for Telegram apps, and one for NexDrive.
pub const SEND: char = '\u{F81C}';
pub const LOCK: char = '\u{F81D}';
pub const SHARE: char = '\u{F81E}';
pub const LINK: char = '\u{F81F}';
pub const PICTURE: char = '\u{F81A}';
pub const FOLDER: char = '\u{F807}';
pub const IMAGE: char = '\u{F800}';
pub const VIDEO: char = '\u{F804}';
pub const RECENT: char = '\u{F801}';
pub const STAR: char = '\u{F802}';
pub const SETTINGS: char = '\u{F803}';
pub const TRASH: char = '\u{F805}';
pub const ALBUM: char = '\u{F806}';
pub const WORD: char = '\u{F810}';
pub const EXCEL: char = '\u{F811}';
pub const SLIDES: char = '\u{F812}';
pub const PDF: char = '\u{F813}';
pub const TEXT: char = '\u{F814}';
pub const ARCHIVE: char = '\u{F815}';
pub const CODE: char = '\u{F816}';
pub const AUDIO: char = '\u{F817}';
pub const APP: char = '\u{F818}';
pub const OTHER: char = '\u{F819}';
pub const SYNCED: char = '\u{E930}';

/// Icon of a file, by category and extension.
pub fn of(cat: Cat, name: &str) -> char {
    match (cat, ext(name).as_str()) {
        (Cat::Folder, _) => FOLDER,
        (Cat::Image, _) => IMAGE,
        (Cat::Video, _) => VIDEO,
        (Cat::Audio, _) => AUDIO,
        (Cat::Archive, _) => ARCHIVE,
        (Cat::Code, _) => CODE,
        (_, "pdf") => PDF,
        (_, "doc" | "docx" | "docm" | "rtf" | "odt") => WORD,
        (_, "xls" | "xlsx" | "xlsm" | "xlsb" | "ods" | "csv" | "tsv") => EXCEL,
        (_, "ppt" | "pptx" | "pptm" | "ppsx" | "odp") => SLIDES,
        (_, "exe" | "msi" | "apk" | "dmg" | "appx" | "msix" | "bat" | "cmd") => APP,
        (Cat::Doc, _) | (_, "log" | "ini" | "cfg" | "conf") => TEXT,
        _ => OTHER,
    }
}
