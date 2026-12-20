// The Windows resources of the programs (icon and version), included by the
// build scripts of crates/app and crates/cli with `include!`.
//
// Writes the compiled resource file (.res) itself, so no crate and no Windows
// SDK lookup is needed: Microsoft's linker takes a .res as it is, and for the
// MinGW builds `windres` turns it into an object. A `cargo check` for Windows
// from Linux only writes the file.

/// One program's version block.
struct Program<'a> {
    /// The cargo binary the resources are linked into.
    bin: &'a str,
    /// The file name it ships under.
    ships_as: &'a str,
    /// What Explorer and Task Manager show.
    description: &'a str,
}

const ICON: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../cli/windows/iwannaread.ico");

/// Links the icon and version into `program`. Does nothing unless the target is Windows.
fn embed(program: &Program) {
    println!("cargo:rerun-if-changed={ICON}");
    println!(
        "cargo:rerun-if-changed={}",
        concat!(env!("CARGO_MANIFEST_DIR"), "/../cli/windows/resources.rs")
    );
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let ico = std::fs::read(ICON).unwrap_or_else(|e| panic!("{ICON}: {e}"));
    let res = out.join(format!("{}.res", program.bin));
    std::fs::write(&res, res_file(&ico, program, env!("CARGO_PKG_VERSION")))
        .unwrap_or_else(|e| panic!("{}: {e}", res.display()));
    let linked = if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        let windres =
            std::env::var("WINDRES").unwrap_or_else(|_| "x86_64-w64-mingw32-windres".into());
        let obj = out.join(format!("{}.res.o", program.bin));
        let done = std::process::Command::new(&windres)
            .args(["-J", "res", "-O", "coff"])
            .arg(&res)
            .arg(&obj)
            .status();
        if !done.is_ok_and(|s| s.success()) {
            println!(
                "cargo:warning={windres} failed: {} has no icon",
                program.bin
            );
            return;
        }
        obj
    } else {
        res
    };
    println!(
        "cargo:rustc-link-arg-bin={}={}",
        program.bin,
        linked.display()
    );
}

/// A .res file: the icon images (type 3), their group (type 14) and the version (type 16).
fn res_file(ico: &[u8], program: &Program, version: &str) -> Vec<u8> {
    let mut res = Vec::new();
    // The empty entry that marks a 32-bit .res file.
    entry(&mut res, 0, 0, &[]);
    let at16 = |i: usize| u16::from_le_bytes([ico[i], ico[i + 1]]);
    let at32 = |i: usize| u32::from_le_bytes([ico[i], ico[i + 1], ico[i + 2], ico[i + 3]]);
    let count = at16(4);
    let mut group = ico[..6].to_vec();
    for n in 0..count {
        // ICONDIRENTRY: 12 bytes the group repeats, then the image's offset.
        let dir = 6 + 16 * usize::from(n);
        let (size, offset) = (at32(dir + 8) as usize, at32(dir + 12) as usize);
        entry(&mut res, 3, n + 1, &ico[offset..offset + size]);
        group.extend_from_slice(&ico[dir..dir + 12]);
        group.extend_from_slice(&(n + 1).to_le_bytes());
    }
    entry(&mut res, 14, 1, &group);
    entry(&mut res, 16, 1, &version_info(program, version));
    res
}

fn pad4(v: &mut Vec<u8>) {
    while !v.len().is_multiple_of(4) {
        v.push(0);
    }
}

fn entry(res: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    res.extend_from_slice(&(data.len() as u32).to_le_bytes());
    res.extend_from_slice(&32u32.to_le_bytes());
    for id in [kind, name] {
        res.extend_from_slice(&0xffffu16.to_le_bytes());
        res.extend_from_slice(&id.to_le_bytes());
    }
    res.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    // MemoryFlags (moveable, pure, discardable) and the language (US English).
    let (flags, language) = if kind == 0 {
        (0, 0)
    } else {
        (0x1030u16, 0x0409u16)
    };
    res.extend_from_slice(&flags.to_le_bytes());
    res.extend_from_slice(&language.to_le_bytes());
    res.extend_from_slice(&[0; 8]); // Version, Characteristics
    res.extend_from_slice(data);
    pad4(res);
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// A block of VS_VERSIONINFO: lengths, type, key, value, children. `text`
/// values count their length in characters, binary ones in bytes.
fn block(key: &str, value: &[u8], text: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let value_len = if text { value.len() / 2 } else { value.len() } as u16;
    let mut b = vec![0, 0];
    b.extend_from_slice(&value_len.to_le_bytes());
    b.extend_from_slice(&u16::from(text).to_le_bytes());
    b.extend_from_slice(&utf16(key));
    pad4(&mut b);
    b.extend_from_slice(value);
    for c in children {
        pad4(&mut b);
        b.extend_from_slice(c);
    }
    let len = b.len() as u16;
    b[..2].copy_from_slice(&len.to_le_bytes());
    b
}

fn version_info(program: &Program, version: &str) -> Vec<u8> {
    // 1.2.3-rc.1 is 1.2.3.0 in the numeric fields.
    let core = version.split(['-', '+']).next().unwrap_or(version);
    let mut n = core.split('.').map(|p| p.parse::<u16>().unwrap_or(0));
    let mut next = || u32::from(n.next().unwrap_or(0));
    let (high, low) = (next() << 16 | next(), next() << 16 | next());
    let mut fixed = Vec::new();
    for v in [
        0xfeef_04bd, // signature
        0x0001_0000, // structure version
        high,
        low, // file version
        high,
        low, // product version
        0x3f,
        0,           // flags mask, flags
        0x0004_0004, // VOS_NT_WINDOWS32
        1,
        0, // VFT_APP
        0,
        0, // date
    ] {
        fixed.extend_from_slice(&u32::to_le_bytes(v));
    }
    let strings: Vec<Vec<u8>> = [
        ("CompanyName", "Lightning Studio LLC"),
        ("FileDescription", program.description),
        ("FileVersion", version),
        ("InternalName", program.bin),
        (
            "LegalCopyright",
            "Copyright \u{a9} 2026 Lightning Studio LLC. GPL-3.0-or-later.",
        ),
        ("OriginalFilename", program.ships_as),
        ("ProductName", "iwannaread"),
        ("ProductVersion", version),
    ]
    .iter()
    .map(|(k, v)| block(k, &utf16(v), true, &[]))
    .collect();
    let table = block("040904b0", &[], true, &strings);
    let translation: Vec<u8> = [0x0409u16, 0x04b0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    block(
        "VS_VERSION_INFO",
        &fixed,
        false,
        &[
            block("StringFileInfo", &[], true, &[table]),
            block(
                "VarFileInfo",
                &[],
                true,
                &[block("Translation", &translation, false, &[])],
            ),
        ],
    )
}
