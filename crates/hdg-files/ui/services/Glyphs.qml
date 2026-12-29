pragma Singleton
import QtQuick

// Pictogrammes Material Design de la Nerd Font, par nom.
QtObject {
    id: root

    readonly property string back: "\u{F0141}"
    readonly property string forward: "\u{F0142}"
    readonly property string expand: "\u{F0140}"
    readonly property string up: "\u{F0143}"
    readonly property string sidebar: "\u{F10AA}"
    readonly property string search: "\u{F0349}"
    readonly property string filter: "\u{F0236}"
    readonly property string list: "\u{F0572}"
    readonly property string grid: "\u{F0570}"
    readonly property string sort: "\u{F04BF}"
    readonly property string menu: "\u{F035C}"
    readonly property string close: "\u{F0156}"
    readonly property string eject: "\u{F01EA}"
    readonly property string check: "\u{F012C}"
    readonly property string copy: "\u{F018F}"
    readonly property string next: "\u{F0142}"
    readonly property string open: "\u{F03CC}"
    readonly property string show: "\u{F0208}"
    readonly property string hide: "\u{F0209}"
    readonly property string plus: "\u{F0415}"
    readonly property string minus: "\u{F0374}"
    readonly property string folderPlus: "\u{F0B9D}"
    readonly property string warning: "\u{F05D6}"

    // Emplacements, éléments et états : les noms viennent du programme.
    readonly property var named: ({
        "home": "\u{F02DC}",
        "folder": "\u{F0256}",
        "desktop": "\u{F0379}",
        "documents": "\u{F09EE}",
        "downloads": "\u{F01DA}",
        "music": "\u{F0387}",
        "pictures": "\u{F0976}",
        "videos": "\u{F0567}",
        "templates": "\u{F09ED}",
        "recent": "\u{F0150}",
        "star": "\u{F04D2}",
        "trash": "\u{F0A7A}",
        "trash-full": "\u{F0A79}",
        "network": "\u{F0317}",
        "remote": "\u{F048D}",
        "disk": "\u{F02CA}",
        "usb": "\u{F129E}",
        "disc": "\u{F05EE}",
        "phone": "\u{F011C}",
        "camera": "\u{F0100}",
        "sd": "\u{F0479}",
        "search": "\u{F0349}",
        "error": "\u{F05D6}",
        "link": "\u{F0339}",
        "lock": "\u{F033E}",
        "image": "\u{F0976}",
        "audio": "\u{F0387}",
        "video": "\u{F0567}",
        "font": "\u{F06D6}",
        "pdf": "\u{F0226}",
        "sheet": "\u{F04EB}",
        "slides": "\u{F0428}",
        "document": "\u{F09EE}",
        "database": "\u{F01BC}",
        "key": "\u{F0306}",
        "program": "\u{F08BB}",
        "archive": "\u{F05C4}",
        "script": "\u{F018D}",
        "text": "\u{F09ED}",
        "code": "\u{F0174}",
        "file": "\u{F0224}",
        "broken": "\u{F0338}",
        "special": "\u{F01A7}"
    })

    function of(name) {
        return named[name] ?? named.file;
    }
}
