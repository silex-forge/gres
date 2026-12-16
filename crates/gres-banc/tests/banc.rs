//! Le banc sur l'hôte, sans QEMU : OVMF, ligne de commande, captures,
//! image FAT, disque GPT.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use gres_banc::disk::{FIRST_USABLE, GptDisk, Part};
use gres_banc::fat::{FatImage, READ_MAX, read_file, short_name};
use gres_banc::machine::{EXIT_PORT, Esp, mouse_steps, tail};
use gres_banc::ovmf::{KNOWN_PATHS, OvmfError};
use gres_banc::{Builder, Error, Ovmf, Picture};
use gres_essai::{campaign, hostile};
use gres_gpt::{Guid, LINUX_FILESYSTEM, SectorRead, TABLE_BYTES_MAX};

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("banc-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// --- OVMF

fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
    let map: BTreeMap<String, OsString> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), OsString::from(v)))
        .collect();
    move |name| map.get(name).cloned()
}

#[test]
fn ovmf_named_by_the_environment_is_taken_as_is() {
    let env = env_of(&[
        ("GALET_OVMF_CODE", "/a/code"),
        ("GALET_OVMF_VARS", "/a/vars"),
    ]);
    let found = Ovmf::locate_with("GALET", &env, &|_| true).unwrap();
    assert_eq!(found.code, Path::new("/a/code"));
    assert_eq!(found.vars, Path::new("/a/vars"));
    // Un fichier absent est nommé, jamais remplacé par un chemin connu.
    let error = Ovmf::locate_with("GALET", &env, &|p| p == Path::new("/a/code")).unwrap_err();
    assert_eq!(
        error,
        OvmfError::Missing(vec![("GALET_OVMF_VARS".into(), "/a/vars".into())])
    );
    // Une seule des deux.
    let env = env_of(&[("SILEX_OVMF_VARS", "/v")]);
    let error = Ovmf::locate_with("SILEX", &env, &|_| true).unwrap_err();
    assert_eq!(
        error,
        OvmfError::Incomplete {
            set: "SILEX_OVMF_VARS".into(),
            unset: "SILEX_OVMF_CODE".into()
        }
    );
    assert!(error.to_string().contains("définir les deux"));
}

#[test]
fn ovmf_is_found_at_a_known_path_or_its_absence_lists_them() {
    let env = env_of(&[]);
    let (code, vars) = KNOWN_PATHS[1];
    let found =
        Ovmf::locate_with("X", &env, &|p| p == Path::new(code) || p == Path::new(vars)).unwrap();
    assert_eq!(
        (found.code.to_str(), found.vars.to_str()),
        (Some(code), Some(vars))
    );
    // Le code sans les variables ne suffit pas.
    let error = Ovmf::locate_with("X", &env, &|p| p == Path::new(code)).unwrap_err();
    let text = error.to_string();
    assert!(
        text.contains("X_OVMF_CODE") && text.contains(vars),
        "{text}"
    );
    match error {
        OvmfError::NotFound { searched, .. } => assert_eq!(searched.len(), 6),
        other => panic!("{other:?}"),
    }
}

// --- ligne de commande

fn ovmf() -> Ovmf {
    Ovmf {
        code: "/f/code.fd".into(),
        vars: "/f/vars.fd".into(),
    }
}

fn joined(builder: &Builder) -> String {
    builder.args().join(" ")
}

#[test]
fn the_command_line_says_what_the_builder_says() {
    let plain = Builder::new(ovmf(), "/w");
    let line = joined(&plain);
    assert!(
        line.starts_with("-machine q35 -accel tcg -cpu max,la57=off -m 256M"),
        "{line}"
    );
    assert!(line.contains("if=pflash,format=raw,readonly=on,file=/f/code.fd"));
    assert!(line.contains("if=pflash,format=raw,file=/w/ovmf-vars.fd"));
    assert!(line.contains("-vga none") && line.contains("-no-reboot"));
    assert!(line.contains("-monitor stdio -serial file:/w/serie.log"));
    assert!(line.contains("romfile=") && line.contains("restrict=on"));
    assert!(!line.contains("isa-debug-exit") && !line.contains("nvme"));

    let full = Builder::new(ovmf(), "/w")
        .kvm(true)
        .memory_mib(1024)
        .resolution(2560, 1600)
        .esp(Esp::Image("/w/esp.img".into()))
        .nvme("/w/disque.img")
        .debug_exit(true)
        .reboot(true)
        .arg("-smp")
        .arg("2");
    let line = joined(&full);
    assert!(
        line.starts_with(
            "-machine q35,kernel-irqchip=split -accel kvm -cpu host,la57=off -m 1024M"
        ),
        "{line}"
    );
    assert!(line.contains("-drive format=raw,file=/w/esp.img"));
    assert!(line.contains("if=none,id=nvme0,format=raw,file=/w/disque.img"));
    assert!(line.contains("nvme,serial=silex,drive=nvme0"));
    assert!(line.contains("VGA,xres=2560,yres=1600,vgamem_mb=16"));
    assert!(line.contains(&format!("isa-debug-exit,iobase={EXIT_PORT:#x},iosize=0x04")));
    assert!(!line.contains("-no-reboot"));
    assert!(line.ends_with("-smp 2"));
    let dir = Builder::new(ovmf(), "/w").esp(Esp::Dir("/w/esp".into()));
    assert!(joined(&dir).contains("-drive format=raw,file=fat:rw:/w/esp"));
}

#[test]
fn video_memory_holds_the_screen() {
    assert_eq!(Builder::video_mib(1024, 768), 16);
    assert_eq!(Builder::video_mib(3840, 2160), 32);
    assert_eq!(Builder::video_mib(7680, 4320), 128);
    assert_eq!(Builder::video_mib(0, 0), 16);
}

#[test]
fn mouse_moves_go_by_small_steps_and_add_up() {
    assert!(mouse_steps(0, 0).is_empty());
    let steps = mouse_steps(-250, 30);
    assert_eq!(steps, [(-100, 30), (-100, 0), (-50, 0)]);
    for (dx, dy) in [(1000, -999), (i32::MAX, i32::MIN + 1), (7, 7)] {
        let steps = mouse_steps(dx, dy);
        let sum = steps.iter().fold((0i64, 0i64), |(x, y), &(a, b)| {
            assert!(a.abs() <= 100 && b.abs() <= 100);
            (x + i64::from(a), y + i64::from(b))
        });
        assert_eq!(sum, (i64::from(dx), i64::from(dy)));
    }
}

#[test]
fn the_tail_keeps_the_last_lines() {
    assert_eq!(tail("a\nb\nc\n", 2), "b\nc");
    assert_eq!(tail("a", 5), "a");
    assert_eq!(tail("", 5), "");
}

// --- captures

fn ppm(width: u32, height: u32, fill: u8) -> Vec<u8> {
    let mut bytes = format!("P6\n{width} {height}\n255\n").into_bytes();
    bytes.extend(std::iter::repeat_n(fill, (width * height * 3) as usize));
    bytes
}

#[test]
fn a_capture_is_read_exactly() {
    let mut bytes = ppm(3, 2, 0);
    let at = bytes.len() - 3;
    bytes[at..].copy_from_slice(&[0x12, 0x34, 0x56]);
    let picture = Picture::from_ppm(&bytes).unwrap();
    assert_eq!((picture.width, picture.height), (3, 2));
    assert_eq!(picture.pixel(2, 1), Some(0x12_3456));
    assert_eq!(picture.pixel(0, 0), Some(0));
    assert_eq!(picture.pixel(3, 0), None);
    assert_eq!(picture.pixel(0, 2), None);
    let black = Picture::from_ppm(&ppm(3, 2, 0)).unwrap();
    assert_eq!(picture.changed(&black), Some(1));
    assert_eq!(picture.changed(&picture), Some(0));
    assert_eq!(
        picture.changed(&Picture::from_ppm(&ppm(2, 3, 0)).unwrap()),
        None
    );
}

#[test]
fn a_capture_that_is_not_one_is_refused() {
    let refused = |bytes: &[u8]| matches!(Picture::from_ppm(bytes), Err(Error::Picture(_)));
    assert!(refused(b""));
    assert!(refused(b"P5\n1 1\n255\n\0"));
    assert!(refused(b"P6\n1 1\n65535\n\0\0\0\0\0\0"));
    assert!(refused(b"P6\n0 1\n255\n"));
    assert!(refused(b"P6\n16385 1\n255\n"));
    assert!(refused(b"P6\n-1 1\n255\n\0\0\0"));
    assert!(refused(b"P6\n1 1\n255\n\0\0"));
    assert!(refused(b"P6\n1 1\n255\n\0\0\0\0"));
    assert!(refused(b"P6\n1 1\n255"));
    // Des captures tronquées ou retournées au hasard : jamais de panique.
    campaign("banc-ppm", 2000, |rng| {
        let mut bytes = ppm(1 + rng.below(9) as u32, 1 + rng.below(9) as u32, 7);
        if rng.chance(1, 2) {
            bytes = hostile::truncated(rng, &bytes);
        } else {
            let len = bytes.len();
            hostile::flip_bit(rng, &mut bytes, 0..len.min(16));
        }
        let _ = Picture::from_ppm(&bytes);
    });
}

// --- FAT

#[test]
fn short_names_are_8_3_in_capitals() {
    assert_eq!(&short_name("bootx64.efi").unwrap(), b"BOOTX64 EFI");
    assert_eq!(&short_name("EFI").unwrap(), b"EFI        ");
    assert_eq!(&short_name("startup.nsh").unwrap(), b"STARTUP NSH");
    for bad in [
        "",
        ".efi",
        "toolongname.txt",
        "a.text",
        "a b",
        "é.txt",
        "a/b",
    ] {
        assert!(short_name(bad).is_err(), "{bad}");
    }
}

fn esp() -> FatImage {
    let mut image = FatImage::new(16 << 20);
    image
        .file("EFI/BOOT/BOOTX64.EFI", vec![0xC3u8; 5000])
        .unwrap()
        .file("startup.nsh", b"echo bonjour\r\n".to_vec())
        .unwrap()
        .file("vide.txt", Vec::new())
        .unwrap();
    image
}

#[test]
fn files_written_to_an_image_are_read_back() {
    let bytes = esp().to_bytes().unwrap();
    assert_eq!(bytes.len(), 16 << 20);
    assert_eq!(&bytes[510..512], &[0x55, 0xAA]);
    assert_eq!(&bytes[54..62], b"FAT16   ");
    assert_eq!(&bytes[43..54], b"NO NAME    ");
    assert_eq!(
        read_file(&bytes, "efi/boot/bootx64.efi").unwrap(),
        Some(vec![0xC3; 5000])
    );
    assert_eq!(
        read_file(&bytes, "STARTUP.NSH").unwrap().as_deref(),
        Some(&b"echo bonjour\r\n"[..])
    );
    assert_eq!(read_file(&bytes, "vide.txt").unwrap(), Some(Vec::new()));
    assert_eq!(read_file(&bytes, "absent.txt").unwrap(), None);
    assert_eq!(read_file(&bytes, "startup.nsh/x").unwrap(), None);
    assert!(read_file(&bytes, "EFI/BOOT").is_err());
    // Mêmes fichiers, mêmes octets.
    assert_eq!(esp().to_bytes().unwrap(), bytes);
}

#[test]
fn an_image_is_a_valid_fat16_volume_for_the_system_tools() {
    let dir = scratch("fsck");
    let path = dir.join("esp.img");
    let mut image = esp();
    // Assez de fichiers pour qu'un dossier prenne plusieurs grappes.
    for i in 0..300 {
        image
            .file(&format!("EFI/LOTS/F{i}.TXT"), vec![i as u8; i])
            .unwrap();
    }
    image.write(&path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    for i in [0usize, 1, 150, 299] {
        assert_eq!(
            read_file(&bytes, &format!("efi/lots/f{i}.txt")).unwrap(),
            Some(vec![i as u8; i])
        );
    }
    match Command::new("fsck.fat").arg("-n").arg(&path).output() {
        Ok(out) => assert!(
            out.status.success(),
            "fsck.fat : {}",
            String::from_utf8_lossy(&out.stdout)
        ),
        Err(_) => eprintln!("fsck.fat absent (dosfstools) : vérification sautée"),
    }
}

#[test]
fn an_image_copies_a_host_tree() {
    let dir = scratch("arbre");
    let tree = dir.join("esp");
    std::fs::create_dir_all(tree.join("EFI/BOOT")).unwrap();
    std::fs::write(tree.join("EFI/BOOT/BOOTX64.EFI"), b"MZ").unwrap();
    std::fs::write(tree.join("kernel.elf"), b"ELF").unwrap();
    let mut image = FatImage::new(8 << 20);
    image.tree(&tree).unwrap();
    let bytes = image.to_bytes().unwrap();
    assert_eq!(
        read_file(&bytes, "EFI/BOOT/BOOTX64.EFI").unwrap(),
        Some(b"MZ".to_vec())
    );
    assert_eq!(
        read_file(&bytes, "KERNEL.ELF").unwrap(),
        Some(b"ELF".to_vec())
    );
    // Un nom long est refusé, pas tronqué.
    std::fs::write(tree.join("nom-bien-trop-long.txt"), b"x").unwrap();
    assert!(FatImage::new(8 << 20).tree(&tree).is_err());
}

#[test]
fn impossible_images_are_refused() {
    assert!(FatImage::new(1 << 20).to_bytes().is_err());
    assert!(FatImage::new(4 << 30).to_bytes().is_err());
    assert!(FatImage::new((8 << 20) + 1).to_bytes().is_err());
    let mut full = FatImage::new(4 << 20);
    full.file("GROS.BIN", vec![1u8; 5 << 20]).unwrap();
    assert!(full.to_bytes().is_err());
    let mut clash = FatImage::new(8 << 20);
    clash.file("A/B.TXT", b"x".to_vec()).unwrap();
    assert!(clash.file("A/B.TXT/C", b"y".to_vec()).is_err());
    assert!(clash.file("A", b"y".to_vec()).is_err());
    // Les plus grands et les plus petits volumes permis.
    assert!(FatImage::new(4 << 20).to_bytes().is_ok());
    assert_eq!(READ_MAX, 64 << 20);
}

#[test]
fn a_mangled_image_never_panics_nor_loops() {
    let good = esp().to_bytes().unwrap();
    campaign("banc-fat", 1500, |rng| {
        let mut bytes = good.clone();
        for _ in 0..1 + rng.index(4) {
            // Volume de 16 Mio : secteur d'amorçage, première FAT (128
            // secteurs), racine (après les deux FAT), début des données.
            let zone = [0..64, 512..2048, 131_584..132_096, 147_968..152_000][rng.index(4)].clone();
            if rng.chance(1, 3) {
                let at = zone.start + rng.index(zone.len() - 4);
                hostile::absurd_field(rng, &mut bytes, at, 2);
            } else {
                hostile::flip_bit(rng, &mut bytes, zone);
            }
        }
        if rng.chance(1, 8) {
            bytes = hostile::truncated(rng, &bytes);
        }
        for path in ["EFI/BOOT/BOOTX64.EFI", "STARTUP.NSH", "VIDE.TXT"] {
            if let Ok(Some(data)) = read_file(&bytes, path) {
                assert!(data.len() <= READ_MAX);
            }
        }
    });
}

// --- disque GPT

/// Le disque d'essai lu par `gres-gpt`, comme Silex le lira.
struct Image<'a>(&'a [u8]);

impl SectorRead for Image<'_> {
    type Error = ();
    fn sector_size(&self) -> usize {
        512
    }
    fn sector_count(&self) -> u64 {
        (self.0.len() / 512) as u64
    }
    fn read_sectors(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), ()> {
        let at = lba as usize * 512;
        buf.copy_from_slice(self.0.get(at..at + buf.len()).ok_or(())?);
        Ok(())
    }
}

fn part(first: u64, sectors: u64, name: &str) -> Part {
    Part {
        kind: LINUX_FILESYSTEM,
        unique: Guid([first as u8; 16]),
        first,
        sectors,
        name: name.to_string(),
        content: Vec::new(),
    }
}

#[test]
fn a_gpt_disk_is_read_by_the_silex_reader() {
    let mut disk = GptDisk::new(65_536, Guid(*b"SILEX-DISQUE-001"));
    let mut system = part(2048, 49_152, "systeme");
    system.content = b"contenu".to_vec();
    disk.part(system).unwrap();
    disk.part(part(51_200, 8192, "silex-essai")).unwrap();
    let bytes = disk.to_bytes().unwrap();
    assert_eq!(bytes.len(), 65_536 * 512);
    assert_eq!(&bytes[2048 * 512..2048 * 512 + 7], b"contenu");
    let mut buffer = vec![0u8; TABLE_BYTES_MAX];
    let table = gres_gpt::read(&mut Image(&bytes), &mut buffer).unwrap();
    let parts: Vec<_> = table.partitions().collect();
    assert_eq!(parts.len(), 2);
    assert_eq!((parts[0].first, parts[0].sectors), (2048, 49_152));
    assert_eq!(String::from_utf16(parts[1].name()).unwrap(), "silex-essai");
    assert_eq!(table.header().usable(), (FIRST_USABLE, 65_536 - 34));
    // La copie de fin de disque porte les mêmes entrées.
    let backup = (65_536 - 33) * 512;
    assert_eq!(&bytes[backup..backup + 16384], &bytes[1024..1024 + 16384]);
    assert_eq!(&bytes[(65_535 * 512)..(65_535 * 512 + 8)], b"EFI PART");
    // Amorce protectrice.
    assert_eq!((bytes[450], &bytes[510..512]), (0xEE, &[0x55, 0xAA][..]));
}

#[test]
fn impossible_partitions_are_refused() {
    let mut disk = GptDisk::new(65_536, Guid([1; 16]));
    disk.part(part(2048, 100, "a")).unwrap();
    assert!(disk.part(part(2100, 100, "sur a")).is_err());
    assert!(disk.part(part(2000, 49, "sur a, par le bas")).is_err());
    assert!(disk.part(part(2148, 10, "bord à bord")).is_ok());
    assert!(
        disk.part(part(FIRST_USABLE - 1, 10, "sur la table"))
            .is_err()
    );
    assert!(
        disk.part(part(65_536 - 34, 1, "dernier secteur utilisable"))
            .is_ok()
    );
    assert!(disk.part(part(65_536 - 33, 1, "sur la copie")).is_err());
    assert!(disk.part(part(3000, 0, "vide")).is_err());
    assert!(disk.part(part(u64::MAX, 2, "au bout du monde")).is_err());
    assert!(disk.part(part(4000, 10, &"n".repeat(37))).is_err());
    let mut big = part(5000, 1, "contenu trop grand");
    big.content = vec![0; 513];
    assert!(disk.part(big).is_err());
    assert!(GptDisk::new(60, Guid([1; 16])).to_bytes().is_err());
}

/// Grappe de départ du premier fichier de la racine, et position de son
/// entrée dans la FAT, lues dans le secteur d'amorçage.
fn first_file(bytes: &[u8]) -> (usize, usize) {
    let u16_at = |at: usize| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
    let reserved = u16_at(14);
    let fat_sectors = u16_at(22);
    let fat_at = reserved * 512;
    let root_at = (reserved + usize::from(bytes[16]) * fat_sectors) * 512;
    (u16_at(root_at + 26), fat_at)
}

#[test]
fn a_looping_or_broken_cluster_chain_is_refused() {
    let mut image = FatImage::new(8 << 20);
    image.file("A.TXT", vec![7u8; 5000]).unwrap();
    let good = image.to_bytes().unwrap();
    assert_eq!(read_file(&good, "A.TXT").unwrap(), Some(vec![7u8; 5000]));
    let (first, fat_at) = first_file(&good);
    assert!(first >= 2);
    let set = |bytes: &mut Vec<u8>, cluster: usize, next: u16| {
        bytes[fat_at + 2 * cluster..fat_at + 2 * cluster + 2].copy_from_slice(&next.to_le_bytes());
    };
    // La première grappe se montre elle-même : la chaîne boucle.
    let mut looping = good.clone();
    set(&mut looping, first, first as u16);
    assert!(matches!(read_file(&looping, "A.TXT"), Err(Error::Fat(_))));
    // Elle montre une grappe libre : la chaîne est rompue.
    let mut broken = good.clone();
    set(&mut broken, first, 0);
    assert!(matches!(read_file(&broken, "A.TXT"), Err(Error::Fat(_))));
    // La chaîne a la bonne longueur mais finit sur une grappe libre au lieu
    // de la marque de fin : rompue aussi.
    let mut last = first;
    loop {
        let at = fat_at + 2 * last;
        let next = usize::from(u16::from_le_bytes([good[at], good[at + 1]]));
        if next >= 0xFFF8 {
            break;
        }
        last = next;
    }
    let mut unterminated = good.clone();
    set(&mut unterminated, last, 0);
    assert!(matches!(
        read_file(&unterminated, "A.TXT"),
        Err(Error::Fat(_))
    ));
    // Le fichier effacé (premier octet 0xE5) n'est plus trouvé.
    let mut deleted = good.clone();
    let reserved = usize::from(u16::from_le_bytes([good[14], good[15]]));
    let fat_sectors = usize::from(u16::from_le_bytes([good[22], good[23]]));
    deleted[(reserved + usize::from(good[16]) * fat_sectors) * 512] = 0xE5;
    assert_eq!(read_file(&deleted, "A.TXT").unwrap(), None);
    // Elle montre une grappe hors du volume.
    let mut outside = good;
    set(&mut outside, first, 0xFFF0);
    assert!(read_file(&outside, "A.TXT").is_err());
}
