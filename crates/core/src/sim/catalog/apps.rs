//! The invented apps.

use super::{App, Habit, Home, ON_DEMAND, Part, TASKLUMEN, habit, part};

const fn app(name: &'static str, publisher: &'static str, home: Home, from_gib: u64) -> App {
    App {
        name,
        publisher,
        home,
        from_gib,
        started_by: "",
        parts: &[],
        windows: &[],
        habit: habit(0, 0, 0, 0, 0),
        sleeps: false,
    }
}

impl App {
    const fn parts(mut self, parts: &'static [Part]) -> Self {
        self.parts = parts;
        self
    }

    const fn windows(mut self, titles: &'static [&'static str]) -> Self {
        self.windows = titles;
        self
    }

    const fn habit(mut self, habit: Habit) -> Self {
        self.habit = habit;
        self
    }

    const fn started_by(mut self, file: &'static str) -> Self {
        self.started_by = file;
        self
    }

    const fn sleeps(mut self) -> Self {
        self.sleeps = true;
        self
    }
}

use Home::{Package, Programs, User};

const BROWSER: &str = r"Northwind\Browser\Application";

pub(in super::super) const APPS: &[App] = &[
    app("Northwind Browser", "Northwind Software", Programs(BROWSER), 3)
        .parts(&[
            part("northwind.exe", 260).size(46, 2150).weight(5),
            part("northwind.exe", 3)
                .args(r#"--type=crashpad-handler "--database=C:\Users\robin\AppData\Local\Northwind\Crash Reports" --annotation=channel=stable"#)
                .size(7, 130)
                .weight(0),
            part("northwind.exe", 340)
                .args("--type=gpu-process --gpu-preferences=UAAAAAAAAADgAAAY --field-trial-handle=2088")
                .size(34, 1180)
                .weight(4),
            part("northwind.exe", 58)
                .args("--type=utility --utility-sub-type=network.mojom.NetworkService --lang=en-US --service-sandbox-type=none")
                .size(16, 610)
                .weight(2),
            part("northwind.exe", 22)
                .args("--type=utility --utility-sub-type=storage.mojom.StorageService --lang=en-US --service-sandbox-type=service")
                .size(11, 290),
            part("northwind.exe", 18)
                .args("--type=utility --utility-sub-type=audio.mojom.AudioService --lang=en-US --service-sandbox-type=audio")
                .size(12, 260),
            part("northwind.exe", 26)
                .args("--type=utility --utility-sub-type=video_capture.mojom.VideoCaptureService --lang=en-US")
                .size(12, 250)
                .weight(0),
            part("northwind.exe", 14)
                .args("--type=utility --utility-sub-type=printing.mojom.PrintBackendService --lang=en-US")
                .size(9, 210)
                .weight(0),
            part("northwind.exe", 16)
                .args("--type=utility --utility-sub-type=data_decoder.mojom.DataDecoderService --lang=en-US")
                .size(9, 200)
                .weight(0),
            part("northwind.exe", 92)
                .args("--type=renderer --extension-process --renderer-client-id=7 --lang=en-US")
                .times(2)
                .size(19, 330),
            part("northwind.exe", 150)
                .args("--type=renderer --lang=en-US --num-raster-threads=4 --renderer-client-id=12")
                .times(10)
                .size(22, 380)
                .weight(2),
        ])
        .windows(&[
            "Weekend in the hills: 12 easy walks - Northwind Browser",
            "Quarterly numbers, draft 3 - Northwind Browser",
        ])
        .habit(habit(170, 900, 120, 240, 22)),
    app("Hedgerow Browser", "Hedgerow Collective", Programs("Hedgerow Browser"), 24)
        .parts(&[
            part("hedgerow.exe", 310).size(82, 1900).weight(4),
            part("hedgerow.exe", 130)
                .args("-contentproc -isForBrowser -prefsHandle 2708 -prefsLen 29371 1 tab")
                .times(5)
                .size(27, 410)
                .weight(2),
            part("hedgerow.exe", 118)
                .args("-contentproc -parentBuildID 20261201091500 -prefsHandle 2012 1 gpu")
                .size(24, 520)
                .weight(2),
            part("hedgerow.exe", 28)
                .args("-contentproc -parentBuildID 20261201091500 -prefsHandle 2140 2 socket")
                .size(9, 260),
            part("hedgerow.exe", 36)
                .args("-contentproc -parentBuildID 20261201091500 -prefsHandle 3316 3 rdd")
                .size(8, 240)
                .weight(0),
            part("hedgerow.exe", 12)
                .args("-contentproc -parentBuildID 20261201091500 -sandboxingKind 0 4 utility")
                .size(7, 220)
                .weight(0),
        ])
        .windows(&["How to prune an apple tree - Hedgerow Browser"])
        .habit(habit(55, 500, 60, 90, 8)),
    app("Harbor Sync", "Harbor Works", Programs("Harbor Sync"), 4)
        .parts(&[
            part("HarborSync.exe", 122).size(58, 1450).weight(6).args("/background"),
            part("HarborSyncHelper.exe", 34).about("Harbor Sync File Watcher").size(12, 290),
            part("HarborShell.exe", 11).about("Harbor Sync Shell Extension Host").size(5, 150).weight(0),
        ])
        .habit(habit(24, 260, 150, 110, 0)),
    app("Lanternfish Video", "Lanternfish Labs", Programs(r"Lanternfish\Video"), 32)
        .parts(&[
            part("lanternfish.exe", 620).size(74, 1620).weight(2),
            part("lanternfish-render.exe", 780)
                .about("Lanternfish Render Engine")
                .args("--queue C:\\Users\\robin\\Videos\\export.lfq --priority normal")
                .size(40, 520)
                .weight(5),
        ])
        .windows(&["Garden timelapse.lfv - Lanternfish Video"])
        .habit(habit(26, 300, 40, 0, 8)),
    app("Tidewater Mail", "Tidewater Post", Package("TidewaterPost.TidewaterMail_8x2kq9d4vn1ta"), 8)
        .parts(&[
            part("TidewaterMail.exe", 236).size(48, 1380).weight(4),
            part("TidewaterFetch.exe", 48).about("Tidewater Mail Delivery").size(15, 420),
        ])
        .windows(&["Inbox (4) - Tidewater Mail"])
        .habit(habit(12, 280, 24, 14, 2)),
    app("Pebbleton Notes", "Quillbrook House", Package("QuillbrookHouse.PebbletonNotes_5m7wd0r3hz8ce"), 4)
        .parts(&[part("Pebbleton.exe", 88).size(24, 760)])
        .windows(&["Shopping list - Pebbleton Notes", "Seeds to order - Pebbleton Notes"])
        .habit(habit(3, 90, 4, 1, 1)),
    app("Fernwhistle Chat", "Fernwhistle", User(r"Programs\Fernwhistle"), 8)
        .parts(&[
            part("Fernwhistle.exe", 124).size(41, 1210).weight(3),
            part("Fernwhistle.exe", 3).args("--type=crashpad-handler --no-rate-limit").size(7, 120).weight(0),
            part("Fernwhistle.exe", 92).args("--type=gpu-process --gpu-preferences=SAAAAAAAAADgAAAI").size(21, 520).weight(2),
            part("Fernwhistle.exe", 38)
                .args("--type=utility --utility-sub-type=network.mojom.NetworkService --lang=en-US")
                .size(14, 380),
            part("Fernwhistle.exe", 262).args("--type=renderer --enable-blink-features --lang=en-US").size(24, 620).weight(5),
        ])
        .windows(&["Allotment group - Fernwhistle Chat"])
        .habit(habit(22, 320, 16, 9, 4)),
    app("Tambourelle Music", "Tambourelle Audio", User("Tambourelle"), 8)
        .parts(&[
            part("Tambourelle.exe", 106).size(38, 1040).weight(3),
            part("Tambourelle.exe", 66).args("--type=gpu-process --lang=en-US").size(18, 430),
            part("Tambourelle.exe", 24)
                .args("--type=utility --utility-sub-type=audio.mojom.AudioService --lang=en-US")
                .size(11, 270)
                .weight(2),
            part("Tambourelle.exe", 168).args("--type=renderer --lang=en-US").size(20, 480).weight(2),
        ])
        .windows(&["Morning light - Tambourelle Music"])
        .habit(habit(30, 160, 12, 42, 3)),
    app("Brackenlight Meetings", "Brackenlight", User(r"Brackenlight\bin"), 16)
        .parts(&[
            part("Brackenlight.exe", 232).size(64, 1720).weight(5),
            part("BrackenlightPresence.exe", 26).about("Brackenlight Presence").size(10, 250),
        ])
        .windows(&["Brackenlight Meetings"])
        .habit(habit(9, 200, 4, 6, 2)),
    app("Brightacre Sheets", "Quillbrook House", Programs(r"Quillbrook\Office"), 16)
        .parts(&[part("sheets.exe", 214).size(34, 1180)])
        .windows(&["Household budget.qbs - Brightacre Sheets"])
        .habit(habit(6, 380, 8, 1, 2)),
    app("Quillbrook Writer", "Quillbrook House", Programs(r"Quillbrook\Writer"), 8)
        .parts(&[part("writer.exe", 246).size(38, 1340)])
        .windows(&["Letter to the council.qbw - Quillbrook Writer"])
        .habit(habit(8, 240, 8, 1, 2)),
    app("Mossgate Code", "Mossgate Tools", User(r"Programs\Mossgate Code"), 24)
        .parts(&[
            part("mossgate.exe", 138).size(42, 1150).weight(3),
            part("mossgate.exe", 108).args("--type=gpu-process --lang=en-US").size(20, 480).weight(2),
            part("mossgate.exe", 372).args("--type=renderer --lang=en-US --window-config=mg-1").size(23, 690).weight(4),
            part("mossgate.exe", 74)
                .args("--type=utility --utility-sub-type=node.mojom.NodeService --inspect-port=0")
                .times(3)
                .size(17, 380),
            part("mossgate-analyzer.exe", 610).about("Mossgate Language Server").size(20, 260).weight(6),
        ])
        .windows(&["main.rs - garden-planner - Mossgate Code"])
        .habit(habit(35, 900, 60, 2, 6)),
    app("Ironwren Build", "Mossgate Tools", User(r"Ironwren\bin"), ON_DEMAND)
        .parts(&[
            part("ironwren.exe", 64).args("build --release").size(12, 240),
            part("ironwren-cc.exe", 190).about("Ironwren Compiler").args("--crate garden_planner --emit link").times(8).size(6, 140).weight(9),
        ])
        .started_by("cinderwick.exe")
        .habit(habit(40, 100, 200, 0, 0)),
    app("Marshlight Racers", "Pixelwharf Games", Programs(r"Pixelwharf\Games\Marshlight Racers"), ON_DEMAND)
        .parts(&[part("MarshlightRacers.exe", 3300).size(96, 2400).args("-fullscreen")])
        .windows(&["Marshlight Racers"])
        .started_by("pixelwharf.exe")
        .habit(habit(60, 0, 0, 0, 0)),
    app("Pixelwharf Launcher", "Pixelwharf Games", Programs(r"Pixelwharf\Launcher"), 16)
        .parts(&[
            part("pixelwharf.exe", 148).size(44, 1260).weight(3).args("-silent"),
            part("pixelwharf-web.exe", 84)
                .about("Pixelwharf Web Helper")
                .args("--type=renderer --lang=en-US")
                .times(2)
                .size(18, 350),
        ])
        .habit(habit(11, 140, 10, 6, 1)),
    app("Kestrelgate VPN", "Kestrelgate Networks", Programs("Kestrelgate VPN"), 8)
        .parts(&[
            part("kestrelgate.exe", 52).size(18, 540),
            part("kestrelgate-service.exe", 38).about("Kestrelgate VPN Service").size(22, 410).weight(3).service(
                "KestrelgateSvc",
                "Kestrelgate VPN Service",
                "Keeps the connection of Kestrelgate VPN open.",
            ),
        ])
        .habit(habit(8, 60, 1, 4, 0)),
    app("Saltmarsh Backup", "Saltmarsh Storage", Programs("Saltmarsh Backup"), 8)
        .parts(&[
            part("SaltmarshTray.exe", 28).about("Saltmarsh Backup Status").size(9, 260),
            part("SaltmarshEngine.exe", 72).about("Saltmarsh Backup Engine").size(26, 480).weight(5).service(
                "SaltmarshBackup",
                "Saltmarsh Backup",
                "Copies changed files to the backup drive.",
            ),
        ])
        .habit(habit(4, 220, 60, 1, 0)),
    app("Foldaway PDF", "Foldaway Documents", Programs("Foldaway PDF"), 16)
        .parts(&[part("foldaway.exe", 136).size(22, 690)])
        .windows(&["Tenancy agreement.pdf - Foldaway PDF"])
        .habit(habit(3, 260, 2, 0, 2)),
    app("Marrowstone Paint", "Marrowstone Arts", Programs("Marrowstone Paint"), 32)
        .parts(&[part("marrowstone.exe", 910).size(52, 1240)])
        .windows(&["Lighthouse at dusk @ 66% - Marrowstone Paint"])
        .habit(habit(10, 500, 10, 0, 6)),
    app("Orchardline Photos", "Orchardline", Package("Orchardline.Photos_2c9fj6t1pxw0m"), 16)
        .parts(&[part("OrchardlinePhotos.exe", 254).size(36, 1120)])
        .windows(&["Summer by the lake - Orchardline Photos"])
        .habit(habit(4, 300, 12, 2, 3)),
    app("Cinderwick Terminal", "Mossgate Tools", Package("MossgateTools.CinderwickTerminal_q4z8sv5n2ybhe"), 16)
        .parts(&[part("cinderwick.exe", 74).size(21, 610)])
        .windows(&["robin@lantern: ~"])
        .habit(habit(3, 80, 0, 0, 2)),
    app("Bluethistle Database", "Bluethistle", Programs(r"Bluethistle\Database\18"), 32)
        .parts(&[part("bluethistled.exe", 420).about("Bluethistle Database Server").size(36, 640).service(
            "BluethistleDb18",
            "Bluethistle Database 18",
            "Stores and searches the data of other programs.",
        )])
        .habit(habit(9, 160, 40, 0, 0)),
    app("Thimbleby Clipboard", "Thimbleby & Daughters", User("Thimbleby"), 4)
        .parts(&[part("thimbleby.exe", 27).size(9, 280)])
        .habit(habit(1, 40, 0, 0, 0)),
    app("Wrenfield Passwords", "Wrenfield Security", Programs("Wrenfield"), 8)
        .parts(&[
            part("Wrenfield.exe", 94).size(26, 700).weight(3),
            part("WrenfieldBridge.exe", 14).about("Wrenfield Browser Bridge").size(6, 170),
        ])
        .habit(habit(2, 90, 1, 1, 0)),
    app("Gustavane Weather", "Gustavane", Package("Gustavane.Weather_7kd3m1x9qt5rg"), 8)
        .parts(&[part("GustavaneWeather.exe", 58).size(19, 620)])
        .windows(&["Gustavane Weather"])
        .habit(habit(2, 60, 1, 2, 0))
        .sleeps(),
    app("Hollowell Calendar", "Tidewater Post", Package("TidewaterPost.HollowellCalendar_8x2kq9d4vn1ta"), 16)
        .parts(&[part("HollowellCalendar.exe", 104).size(23, 780)])
        .windows(&["December - Hollowell Calendar"])
        .habit(habit(2, 110, 1, 1, 0)),
    app("Inkwharf Print Center", "Inkwharf Devices", Programs("Inkwharf"), 4)
        .parts(&[part("InkwharfTray.exe", 24).size(8, 240)])
        .habit(habit(1, 30, 0, 0, 0)),
    app("Timbrelane Audio Console", "Timbrelane Sound", Programs(r"Timbrelane\Audio"), 4)
        .parts(&[
            part("TimbrelaneConsole.exe", 21).size(8, 230),
            part("TimbrelaneService.exe", 9).about("Timbrelane Audio Service").size(7, 160).service(
                "TimbrelaneAudio",
                "Timbrelane Audio Service",
                "Applies the settings of the sound card.",
            ),
        ])
        .habit(habit(2, 20, 0, 0, 0)),
    app("Nimblefin Updater", "Nimblefin", Programs(r"Common Files\Nimblefin"), 4)
        .parts(&[part("NimblefinUpdate.exe", 17).size(8, 210).service(
            "NimblefinUpdate",
            "Nimblefin Update Service",
            "Looks for new versions of installed programs.",
        )])
        .habit(habit(1, 70, 4, 3, 0)),
    app("Glasshollow Capture", "Glasshollow", Programs("Glasshollow"), 16)
        .parts(&[part("glasshollow.exe", 62).size(17, 460).elevated()])
        .habit(habit(3, 50, 0, 0, 1)),
    app("Stoneferry Remote", "Stoneferry Systems", Programs("Stoneferry Remote"), 32)
        .parts(&[
            part("stoneferry.exe", 41).size(13, 390),
            part("stoneferryd.exe", 33).about("Stoneferry Remote Service").size(19, 350).weight(2).service(
                "StoneferryRemote",
                "Stoneferry Remote Service",
                "Waits for remote connections that the user has allowed.",
            ),
        ])
        .habit(habit(3, 30, 0, 1, 0)),
    app("Maplewick Reader", "Maplewick Press", Programs("Maplewick Reader"), 32)
        .parts(&[part("maplewick.exe", 126).size(20, 580)])
        .windows(&["The salt road - Maplewick Reader"])
        .habit(habit(1, 70, 0, 0, 1)),
    app("Dovecote Planner", "Fernwhistle", User(r"Programs\Dovecote"), 32)
        .parts(&[
            part("Dovecote.exe", 88).size(31, 830).weight(2),
            part("Dovecote.exe", 58).args("--type=gpu-process --lang=en-US").size(17, 400),
            part("Dovecote.exe", 112).args("--type=renderer --lang=en-US").size(19, 410).weight(2),
        ])
        .windows(&["This week - Dovecote Planner"])
        .habit(habit(6, 120, 2, 2, 1)),
    app("Peppergrove Recipes", "Peppergrove Kitchen", Package("PeppergroveKitchen.Recipes_h6b2yw8r4jc0k"), 32)
        .parts(&[part("Peppergrove.exe", 146).size(25, 720)])
        .windows(&["Leek and potato soup - Peppergrove Recipes"])
        .habit(habit(2, 60, 0, 0, 0))
        .sleeps(),
    app("Emberlane Wallpaper", "Emberlane", Programs("Emberlane"), 16)
        .parts(&[part("emberlane.exe", 118).size(19, 420)])
        .habit(habit(14, 30, 1, 0, 12)),
    app("Lintelmoor Home", "Lintelmoor Devices", Package("LintelmoorDevices.Home_x1n5gq7e3vd9s"), 32)
        .parts(&[part("LintelmoorHome.exe", 84).size(22, 640)])
        .habit(habit(3, 50, 0, 2, 0)),
    app("Paperlark Studio", "Paperlark", Programs("Paperlark Studio"), 32)
        .parts(&[
            part("paperlark.exe", 940).size(58, 1510).weight(6),
            part("paperlark-preview.exe", 160).about("Paperlark Preview").size(16, 320),
        ])
        .windows(&["Spring catalogue, 48 pages - Paperlark Studio"])
        .habit(habit(12, 420, 14, 0, 4)),
    app("Tallowmere Ledger", "Tallowmere Accounts", Programs(r"Tallowmere\Ledger"), 32)
        .parts(&[part("ledger.exe", 172).size(21, 610)])
        .windows(&["Allotment society 2026 - Tallowmere Ledger"])
        .habit(habit(2, 130, 3, 0, 1)),
    app("Farthingale Maps", "Farthingale", Package("Farthingale.Maps_0t8pz4k6ua2wf"), 32)
        .parts(&[part("FarthingaleMaps.exe", 198).size(28, 800)])
        .windows(&["Farthingale Maps"])
        .habit(habit(2, 60, 0, 0, 0))
        .sleeps(),
    app("Plumewright Translate", "Plumewright", User(r"Programs\Plumewright"), 16)
        .parts(&[part("plumewright.exe", 72).size(16, 430)])
        .habit(habit(1, 60, 0, 1, 0)),
    // It calls itself like the antivirus of Windows, as some unwanted programs do.
    app("Quickmend Tuner", "", User(r"Temp\qmt"), ON_DEMAND)
        .parts(&[part("MsMpEng.exe", 41).size(12, 260)])
        .habit(habit(3, 60, 4, 2, 0)),
    app(TASKLUMEN, "The Tasklumen authors", User(r"Programs\Tasklumen"), 0)
        .parts(&[part("tasklumen.exe", 46).size(17, 420)])
        .windows(&["Tasklumen"])
        .habit(habit(5, 10, 1, 0, 2)),
];
