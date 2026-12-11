//! Recognizes the game engine an executable belongs to by the files beside it.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Archives read per extension: games may hold dozens, and the first ones tell the format.
const FILES_READ: usize = 8;

#[derive(Debug, PartialEq)]
pub(super) struct Engine {
    pub(super) name: &'static str,
    /// Whether the files alone show a game. Otherwise other programs may have such files too, so
    /// something else, such as the title, must point to a game as well.
    pub(super) certain: bool,
}

/// A folder's path and the names in it, in lower case.
struct Folder {
    path: PathBuf,
    names: Vec<String>,
}

impl Folder {
    fn open(path: PathBuf) -> Option<Self> {
        let names = std::fs::read_dir(&path)
            .ok()?
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_lowercase())
            .collect();
        Some(Self { path, names })
    }

    /// Whether the folder has the name, given in lower case.
    fn has(&self, name: &str) -> bool {
        self.names.iter().any(|existing| existing == name)
    }

    fn files<'a>(&'a self, extension: &'a str) -> impl Iterator<Item = &'a String> {
        self.names
            .iter()
            .filter(move |name| name.ends_with(extension))
    }

    fn count(&self, extension: &str) -> usize {
        self.files(extension).count()
    }

    fn exists(&self, path: &str) -> bool {
        self.path.join(path).exists()
    }

    fn open_files<'a>(&'a self, extension: &'a str) -> impl Iterator<Item = File> + 'a {
        self.files(extension)
            .take(FILES_READ)
            .filter_map(|name| File::open(self.path.join(name)).ok())
    }

    /// Whether a file with the extension starts with the signature.
    fn starts_with(&self, extension: &str, signature: &[u8]) -> bool {
        self.open_files(extension)
            .any(|file| reads(file, signature))
    }

    /// Whether a file with the extension has the signature that many bytes before its end.
    fn ends_with(&self, extension: &str, offset: i64, signature: &[u8]) -> bool {
        self.open_files(extension)
            .any(|mut file| file.seek(SeekFrom::End(-offset)).is_ok() && reads(file, signature))
    }
}

fn reads(mut file: File, signature: &[u8]) -> bool {
    let mut bytes = vec![0; signature.len()];
    file.read_exact(&mut bytes).is_ok() && bytes == signature
}

struct Game {
    folder: Folder,
    /// The executable's name without its extension, in lower case.
    stem: String,
}

impl Game {
    /// Whether the check holds for the game's folder or one of the folders in it.
    fn any(&self, folders: &[&str], check: impl Fn(&Folder) -> bool) -> bool {
        check(&self.folder)
            || folders.iter().any(|name| {
                Folder::open(self.folder.path.join(name)).is_some_and(|folder| check(&folder))
            })
    }
}

type Check = fn(&Game) -> bool;

/// Engines whose files no other program is expected to have.
const CERTAIN: [(&str, Check); 38] = [
    ("KiriKiri", |game| {
        game.any(&["arc"], |folder| folder.starts_with(".xp3", b"XP3\r\n"))
    }),
    ("BGI", |game| {
        game.folder.has("bgi.exe")
            || game.folder.has("bgi.gdb")
            || game.folder.starts_with(".arc", b"BURIKO ARC")
            || game.folder.starts_with(".arc", b"PackFile    ")
    }),
    ("YU-RIS", |game| {
        game.folder.has("yscfg.dat")
            || game.any(&["pac"], |folder| folder.starts_with(".ypf", b"YPF\0"))
    }),
    ("Artemis", |game| game.folder.starts_with(".pfs", b"pf")),
    ("QLIE", |game| {
        game.any(&["gamedata"], |folder| {
            folder.ends_with(".pack", 28, b"FilePackVer")
        })
    }),
    ("TanukiSoft", |game| {
        game.folder.starts_with(".tac", b"TArc") || game.folder.count(".tac") >= 3
    }),
    ("Entis GLS", |game| {
        game.folder.starts_with(".noa", b"Entis\x1a")
    }),
    ("SiglusEngine", |game| {
        game.folder.has("siglusengine.exe") || game.folder.has("scene.pck")
    }),
    ("ExHIBIT", |game| {
        game.folder.has("exhibit.ini") || game.folder.starts_with(".gyu", b"GYU\x1a")
    }),
    ("CMVS", |game| {
        game.folder.has("cmvs.cfg")
            || game.any(&["data/pack"], |folder| folder.starts_with(".cpz", b"CPZ"))
    }),
    ("CatSystem2", |game| {
        game.folder.has("cs2.exe") || game.folder.starts_with(".int", b"KIF\0")
    }),
    ("Ren'Py", |game| {
        game.folder.has("renpy") && game.folder.has("game")
    }),
    ("AliceSoft System", |game| {
        game.folder.starts_with(".afa", b"AFAH") || game.folder.count(".ald") > 0
    }),
    ("Unity", |game| {
        game.folder.has("unityplayer.dll")
            || ["globalgamemanagers", "data.unity3d", "mainData"]
                .iter()
                .any(|file| game.folder.exists(&format!("{}_Data/{file}", game.stem)))
    }),
    ("Unreal Engine", is_unreal),
    ("Godot", |game| {
        File::open(game.folder.path.join(format!("{}.pck", game.stem)))
            .is_ok_and(|file| reads(file, b"GDPC"))
    }),
    ("RPG Maker XP/VX/VX Ace", |game| {
        [".rgssad", ".rgss2a", ".rgss3a"]
            .iter()
            .any(|extension| game.folder.count(extension) > 0)
            || game.any(&["system"], |folder| {
                folder.files(".dll").any(|name| name.starts_with("rgss"))
            })
    }),
    ("RPG Maker MV/MZ", |game| {
        ["www/js/rpg_core.js", "js/rpg_core.js", "js/rmmz_core.js"]
            .iter()
            .any(|path| game.folder.exists(path))
    }),
    ("WOLF RPG Editor", |game| {
        [
            "Data.wolf",
            "Data/BasicData.wolf",
            "Data/BasicData/Game.dat",
        ]
        .iter()
        .any(|path| game.folder.exists(path))
    }),
    ("NScripter", |game| {
        game.folder.has("nscript.dat") || game.folder.has("arc.nsa")
    }),
    ("RealLive", |game| {
        game.folder.has("reallive.exe")
            || game.any(&["reallivedata"], |folder| {
                folder.has("seen.txt") && folder.has("gameexe.ini")
            })
    }),
    ("AdvHD", |game| {
        game.folder.has("advhd.exe") || game.folder.has("rio.arc")
    }),
    ("Majiro", |game| {
        game.folder.starts_with(".arc", b"MajiroArcV")
    }),
    ("Musica", |game| game.folder.has("scr.paz")),
    ("Softpal", |game| {
        game.any(&["dll"], |folder| folder.has("pal.dll"))
            || game.folder.starts_with(".pac", b"PAC ")
    }),
    ("NeXAS", |game| game.folder.starts_with(".pac", b"PAC\0")),
    ("AI6WIN", |game| {
        game.folder.has("mes.arc") && game.folder.count(".arc") >= 2
    }),
    ("TyranoScript", |game| {
        game.folder.has("tyrano") || game.folder.exists("resources/app/tyrano")
    }),
    ("KaGuYa", |game| {
        game.any(&["arc"], |folder| {
            [b"UF01".as_slice(), b"LIN2", b"LINK3", b"LINK5", b"LINK6"]
                .iter()
                .any(|signature| folder.starts_with(".arc", signature))
        })
    }),
    ("Light.vn", |game| game.folder.has("lighttests.exe")),
    ("Escu:de", |game| {
        game.folder.starts_with(".bin", b"ESC-ARC")
    }),
    ("N2System", |game| {
        game.folder.starts_with(".npa", b"NPA") || game.folder.starts_with(".npk", b"NPK")
    }),
    ("rUGP", |game| game.folder.count(".rio") > 0),
    ("Leaf", |game| game.folder.starts_with(".pak", b"KCAP")),
    ("Malie", |game| game.folder.starts_with(".lib", b"LIB")),
    // The names of these engines are unknown, so the files they are recognized by stand for them.
    ("IGA", |game| game.folder.starts_with(".iga", b"IGA0")),
    ("FPK", |game| game.folder.count(".fpk") >= 3),
    ("FileInfo.xml", |game| {
        game.folder.has("fileinfo.xml") && game.folder.count(".arc") >= 3
    }),
];

/// Engines known only by extensions and names that other programs may use too.
const UNCERTAIN: [(&str, Check); 7] = [
    ("Propeller", |game| game.folder.count(".mpk") > 0),
    ("ShSystem", |game| {
        game.folder.count(".hxp") > 0 || game.folder.count(".hst") > 0
    }),
    ("SystemNNN", |game| {
        game.folder.count(".nnn") > 0 || game.folder.count(".spt") > 0
    }),
    ("TmrHiro ADV System", |game| game.folder.count(".srp") > 0),
    ("LiveMaker", |game| game.folder.has("live.dll")),
    ("KaGuYa", |game| game.folder.has("message.dat")),
    ("N2System", |game| game.folder.count(".npa") > 0),
];

/// Whether packaged game content belongs to the executable. The engine's own folder is not
/// enough, as other programs are built with the engine too. The executable is either the game in
/// `Project\Binaries\Win64` or its launcher, beside the project's folder.
fn is_unreal(game: &Game) -> bool {
    game.folder.exists("../../Content/Paks")
        || (game.folder.has("engine")
            && game
                .folder
                .names
                .iter()
                .any(|name| game.folder.exists(&format!("{name}/Content/Paks"))))
}

pub(super) fn detect(executable: &Path) -> Option<Engine> {
    let game = Game {
        folder: Folder::open(executable.parent()?.to_owned())?,
        stem: executable.file_stem()?.to_string_lossy().to_lowercase(),
    };
    let find = |engines: &[(&'static str, Check)], certain| {
        engines
            .iter()
            .find(|(_, check)| check(&game))
            .map(|&(name, _)| Engine { name, certain })
    };
    find(&CERTAIN, true).or_else(|| find(&UNCERTAIN, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestGame(PathBuf);

    impl TestGame {
        fn new(files: &[(&str, &[u8])]) -> Self {
            let root =
                std::env::temp_dir().join(format!("primula-engine-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&root).unwrap();
            for (path, content) in files {
                let path = root.join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, content).unwrap();
            }
            Self(root)
        }

        fn detect(&self, executable: &str) -> Option<Engine> {
            detect(&self.0.join(executable))
        }
    }

    impl Drop for TestGame {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn certain(name: &'static str) -> Option<Engine> {
        Some(Engine {
            name,
            certain: true,
        })
    }

    #[test]
    fn archives_are_recognized_by_their_signature() {
        for (file, content, name) in [
            ("DATA.XP3", b"XP3\r\n \n\x1a".as_slice(), "KiriKiri"),
            ("pac/data.ypf", b"YPF\0\xf4\x01", "YU-RIS"),
            ("script.pac", b"PAC\0\x1f", "NeXAS"),
            ("script.pac", b"PAC \0\0", "Softpal"),
            ("data.npk", b"NPK2\x02", "N2System"),
            ("script.bin", b"ESC-ARC2", "Escu:de"),
            ("data.pak", b"KCAP\0", "Leaf"),
        ] {
            let game = TestGame::new(&[(file, content)]);
            assert_eq!(game.detect("game.exe"), certain(name), "{file}");
            let other = TestGame::new(&[(file, b"something else")]);
            assert_eq!(other.detect("game.exe"), None, "{file}");
        }
    }

    #[test]
    fn archives_are_recognized_by_the_signature_at_their_end() {
        let mut content = vec![0; 100];
        content.extend(b"FilePackVer3.0\0\0");
        content.extend([0; 12]);
        let game = TestGame::new(&[("GameData/data0.pack", &content)]);
        assert_eq!(game.detect("game.exe"), certain("QLIE"));
        let short = TestGame::new(&[("GameData/data0.pack", b"short")]);
        assert_eq!(short.detect("game.exe"), None);
    }

    #[test]
    fn data_named_after_the_executable_must_belong_to_it() {
        let game = TestGame::new(&[("Game_Data/globalgamemanagers", b""), ("game.pck", b"GDPC")]);
        assert_eq!(game.detect("Game.exe"), certain("Unity"));
        assert_eq!(game.detect("Tool.exe"), None);
        let godot = TestGame::new(&[("game.pck", b"GDPC\x02")]);
        assert_eq!(godot.detect("game.exe"), certain("Godot"));
    }

    #[test]
    fn unreal_needs_game_content() {
        let game = TestGame::new(&[
            ("Engine/Binaries/tool.dll", b""),
            ("Project/Content/Paks/game.pak", b""),
            ("Project/Binaries/Win64/Game.exe", b""),
        ]);
        assert_eq!(game.detect("Game.exe"), certain("Unreal Engine"));
        assert_eq!(
            game.detect("Project/Binaries/Win64/Game.exe"),
            certain("Unreal Engine")
        );
        let service = TestGame::new(&[("Engine/Binaries/tool.dll", b"")]);
        assert_eq!(service.detect("Service.exe"), None);
    }

    #[test]
    fn files_other_programs_may_have_are_uncertain() {
        let game = TestGame::new(&[("message.dat", b"")]);
        assert_eq!(
            game.detect("game.exe"),
            Some(Engine {
                name: "KaGuYa",
                certain: false
            })
        );
        let web_app = TestGame::new(&[("resources/app.asar", b""), ("nw.dll", b"")]);
        assert_eq!(web_app.detect("app.exe"), None);
        assert_eq!(detect(Path::new(r"C:\missing-folder\game.exe")), None);
    }
}
