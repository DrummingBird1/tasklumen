//! What the build scripts of the programs that can run with administrator rights share, and a test
//! that it has arrived in the finished program.

use std::path::Path;

mod version;

pub use version::COMPANY;

/// The product name in a build that trusts the keys of a test (`crates/update`). It must differ.
const TEST_PRODUCT: &str = "Tasklumen (test)";

/// Call this from `build.rs` for each program file of the package: it gets the icon, the product, the
/// version, the company and this description, which names the part (contracts C55).
pub fn version(file: &str, description: &str) {
    println!("cargo::rerun-if-env-changed=TASKLUMEN_TEST_KEYS");
    let variable = |name| std::env::var(name).expect("cargo sets it");
    if variable("CARGO_CFG_TARGET_ENV") != "msvc" {
        return;
    }
    let product = if std::env::var_os("TASKLUMEN_TEST_KEYS").is_some() {
        TEST_PRODUCT
    } else {
        "Tasklumen"
    };
    let details = version::Details {
        product,
        version: &variable("CARGO_PKG_VERSION"),
        description,
        file,
    };
    let path = Path::new(&variable("OUT_DIR")).join(format!("{file}.res"));
    std::fs::write(&path, version::resource(&details, version::ICON)).expect("the folder is ours");
    println!("cargo::rustc-link-arg-bin={file}={}", path.display());
}

/// Libraries that the program or a library of Windows asks for come from System32 only.
/// `LOAD_LIBRARY_SEARCH_SYSTEM32`.
const SYSTEM32_ONLY: u16 = 0x800;

/// Call this from `build.rs` with the application manifest of the program, a file beside it.
pub fn program(manifest: &str) {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed={manifest}");
    let variable = |name| std::env::var(name).expect("cargo sets it");
    if variable("CARGO_CFG_TARGET_ENV") != "msvc" {
        return;
    }
    // Only a program of this profile goes to a user, and the script itself cannot set the flag.
    let for_users = Path::new(&variable("OUT_DIR"))
        .iter()
        .any(|folder| folder == "release-privileged");
    if for_users && !variable("CARGO_ENCODED_RUSTFLAGS").contains("control-flow-guard") {
        println!("cargo::error=this profile needs the settings in .cargo/privileged.toml");
    }
    let manifest = Path::new(&variable("CARGO_MANIFEST_DIR")).join(manifest);
    assert!(manifest.is_file(), "{} is missing", manifest.display());
    for option in [
        "/MANIFEST:EMBED".to_owned(),
        // The linker would add a level of its own. The file names it.
        "/MANIFESTUAC:NO".to_owned(),
        format!("/MANIFESTINPUT:{}", manifest.display()),
        format!("/DEPENDENTLOADFLAG:{SYSTEM32_ONLY:#x}"),
        // Anything that is wrong here must not be just a line in a log.
        "/WX".to_owned(),
    ] {
        println!("cargo::rustc-link-arg-bins={option}");
    }
}

/// What a manifest says about the rights of the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    AsInvoker,
    RequireAdministrator,
}

/// For a test of each program: panics if the file is not built as [`program`] wants it.
pub fn check(program: &str, level: Level) {
    let image = Image(std::fs::read(program).expect("the program has been built"));

    let wanted = match level {
        Level::AsInvoker => "asInvoker",
        Level::RequireAdministrator => "requireAdministrator",
    };
    let text = image.manifest();
    for word in [
        format!(r#"level="{wanted}""#),
        r#"uiAccess="false""#.to_owned(),
        "PerMonitorV2".to_owned(),
        "longPathAware".to_owned(),
        "{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}".to_owned(),
    ] {
        assert!(
            text.contains(&word),
            "{word} is not in the manifest: {text}"
        );
    }

    assert_eq!(image.dependent_load_flags(), SYSTEM32_ONLY);
    check_version(program);

    let system32 = Path::new(&std::env::var("SystemRoot").unwrap()).join("System32");
    let libraries = image.libraries();
    assert!(libraries.iter().any(|name| name == "kernel32.dll"));
    for name in libraries {
        assert!(
            name.starts_with("api-ms-win-") || system32.join(&name).is_file(),
            "{name} is not a part of Windows"
        );
        assert!(
            !name.starts_with("vcruntime") && !name.starts_with("msvcp"),
            "{name} is missing on a new PC, see .cargo/config.toml"
        );
    }
}

/// For a test of each program: panics if the file does not carry the icon and the details of
/// [`version`].
pub fn check_version(program: &str) {
    let image = std::fs::read(program).expect("the program has been built");
    let strings = version::strings_in(&image);
    let value = |key: &str| {
        let found = strings.iter().find(|(name, _)| name == key);
        found.map(|(_, value)| value.clone()).unwrap_or_default()
    };
    assert_eq!(value("CompanyName"), COMPANY);
    assert!(["Tasklumen", TEST_PRODUCT].contains(&value("ProductName").as_str()));
    assert_eq!(value("ProductVersion"), env!("CARGO_PKG_VERSION"));
    assert_eq!(value("FileVersion"), env!("CARGO_PKG_VERSION"));
    assert!(value("FileDescription").starts_with("Tasklumen"));
    let file = Path::new(program).file_name().unwrap().to_string_lossy();
    assert!(value("OriginalFilename").eq_ignore_ascii_case(&file));
    assert!(version::has_icon(&image), "{file} has no icon");
}

/// A 64-bit program file. Only for files that our own linker has written, so a wrong number may
/// panic.
struct Image(Vec<u8>);

impl Image {
    fn u16(&self, at: usize) -> u16 {
        u16::from_le_bytes(self.0[at..at + 2].try_into().unwrap())
    }

    fn u32(&self, at: usize) -> usize {
        u32::from_le_bytes(self.0[at..at + 4].try_into().unwrap()) as usize
    }

    fn headers(&self) -> usize {
        let headers = self.u32(0x3c);
        assert_eq!(&self.0[headers..headers + 4], b"PE\0\0");
        assert_eq!(self.u16(headers + 24), 0x20b, "not a 64-bit program");
        headers
    }

    /// The place in the file of an address in memory.
    fn offset(&self, address: usize) -> usize {
        let headers = self.headers();
        let sections = headers + 24 + usize::from(self.u16(headers + 20));
        (0..usize::from(self.u16(headers + 6)))
            .map(|index| sections + index * 40)
            .find_map(|section| {
                let start = self.u32(section + 12);
                let size = self.u32(section + 16);
                (start..start + size)
                    .contains(&address)
                    .then(|| address - start + self.u32(section + 20))
            })
            .expect("an address outside the file")
    }

    /// The place in the file of one of the tables that the headers name.
    fn table(&self, index: usize) -> usize {
        self.offset(self.u32(self.headers() + 24 + 112 + index * 8))
    }

    fn dependent_load_flags(&self) -> u16 {
        const LOAD_CONFIG: usize = 10;
        self.u16(self.table(LOAD_CONFIG) + 78)
    }

    fn libraries(&self) -> Vec<String> {
        const IMPORTS: usize = 1;
        (0..)
            .map(|index| self.u32(self.table(IMPORTS) + index * 20 + 12))
            .take_while(|name| *name != 0)
            .map(|name| {
                let text = self.0[self.offset(name)..].iter();
                text.take_while(|byte| **byte != 0)
                    .map(|byte| char::from(byte.to_ascii_lowercase()))
                    .collect()
            })
            .collect()
    }

    fn manifest(&self) -> String {
        let find = |word: &[u8]| self.0.windows(word.len()).position(|part| part == word);
        let start = find(b"<assembly").expect("no manifest");
        let end = find(b"</assembly>").expect("no end of the manifest");
        String::from_utf8(self.0[start..end].to_vec()).unwrap()
    }
}
