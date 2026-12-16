//! Un scénario réel : une ESP en image FAT dont l'application UEFI
//! (`EFI/BOOT/BOOTX64.EFI`, quelques dizaines d'octets assemblés ici) écrit
//! une ligne sur la console — qu'OVMF recopie sur la ligne série — puis
//! éteint la machine ; démarrée sous QEMU avec KVM (si l'hôte l'offre) et
//! en émulation pure. Pas de shell UEFI : tous les OVMF n'en ont pas.
//!
//! Sauté si QEMU ou OVMF manquent, sauf `GRES_BANC_QEMU=1` (alors exigé).
//! `GRES_BANC_NO_KVM` (définie) : émulation seule.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use gres_banc::fat::{FatImage, read_file};
use gres_banc::machine::{Esp, kvm_wanted};
use gres_banc::{Builder, Error, Ovmf, Picture};

const LINE: &str = "GRES-BANC-BONJOUR";

fn black_ppm(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = format!("P6\n{width} {height}\n255\n").into_bytes();
    bytes.resize(bytes.len() + (width * height * 3) as usize, 0);
    bytes
}

/// QEMU et OVMF présents ? Sinon, sauté (ou échec si exigé).
fn ovmf() -> Option<Ovmf> {
    let required = std::env::var_os("GRES_BANC_QEMU").is_some();
    let qemu = Command::new("qemu-system-x86_64")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    match (qemu, Ovmf::locate("GRES")) {
        (true, Ok(ovmf)) => Some(ovmf),
        (qemu, ovmf) => {
            let why = format!("QEMU présent : {qemu} ; OVMF : {ovmf:?}");
            assert!(!required, "scénario QEMU exigé mais impossible : {why}");
            eprintln!("scénario QEMU sauté : {why}");
            None
        }
    }
}

/// Une application UEFI x86-64 (PE32+) qui écrit `line` par
/// `ConOut->OutputString` puis éteint la machine par
/// `RuntimeServices->ResetSystem(EfiResetShutdown)`.
fn efi_app(line: &str) -> Vec<u8> {
    #[rustfmt::skip]
    let mut code: Vec<u8> = vec![
        0x53,                               // push rbx
        0x48, 0x83, 0xEC, 0x20,             // sub rsp, 0x20 (ombre de l'ABI)
        0x48, 0x89, 0xD3,                   // mov rbx, rdx (table système)
        0x48, 0x8B, 0x4B, 0x40,             // mov rcx, [rbx + 64] (ConOut)
        0x48, 0x8D, 0x15, 31, 0, 0, 0,      // lea rdx, [rip + 31] (le texte)
        0xFF, 0x51, 0x08,                   // call [rcx + 8] (OutputString)
        0x48, 0x8B, 0x43, 0x58,             // mov rax, [rbx + 88] (RuntimeServices)
        0xB9, 0x02, 0x00, 0x00, 0x00,       // mov ecx, 2 (EfiResetShutdown)
        0x31, 0xD2,                         // xor edx, edx
        0x45, 0x31, 0xC0,                   // xor r8d, r8d
        0x45, 0x31, 0xC9,                   // xor r9d, r9d
        0xFF, 0x50, 0x68,                   // call [rax + 104] (ResetSystem)
        0x31, 0xC0,                         // xor eax, eax
        0x48, 0x83, 0xC4, 0x20,             // add rsp, 0x20
        0x5B,                               // pop rbx
        0xC3,                               // ret
    ];
    assert_eq!(
        code.len(),
        50,
        "le texte doit suivre le code (lea rip + 31)"
    );
    for unit in format!("{line}\r\n\0").encode_utf16() {
        code.extend(unit.to_le_bytes());
    }
    assert!(code.len() <= 0x200);
    let mut image = vec![0u8; 0x400];
    let put = |image: &mut Vec<u8>, at: usize, bytes: &[u8]| {
        image[at..at + bytes.len()].copy_from_slice(bytes);
    };
    // En-tête DOS : « MZ » et la position de l'en-tête PE.
    put(&mut image, 0, b"MZ");
    put(&mut image, 0x3C, &0x40u32.to_le_bytes());
    // Signature et en-tête COFF : x86-64, une section, en-tête optionnel
    // de 240 octets, exécutable.
    put(&mut image, 0x40, b"PE\0\0");
    put(&mut image, 0x44, &0x8664u16.to_le_bytes());
    put(&mut image, 0x46, &1u16.to_le_bytes());
    put(&mut image, 0x54, &0xF0u16.to_le_bytes());
    put(&mut image, 0x56, &0x0022u16.to_le_bytes());
    // En-tête optionnel PE32+.
    let o = 0x58;
    put(&mut image, o, &0x20Bu16.to_le_bytes());
    put(&mut image, o + 4, &0x200u32.to_le_bytes()); // taille du code
    put(&mut image, o + 16, &0x1000u32.to_le_bytes()); // point d'entrée
    put(&mut image, o + 20, &0x1000u32.to_le_bytes()); // début du code
    put(&mut image, o + 32, &0x1000u32.to_le_bytes()); // alignement en mémoire
    put(&mut image, o + 36, &0x200u32.to_le_bytes()); // alignement dans le fichier
    put(&mut image, o + 56, &0x2000u32.to_le_bytes()); // taille en mémoire
    put(&mut image, o + 60, &0x200u32.to_le_bytes()); // taille des en-têtes
    put(&mut image, o + 68, &10u16.to_le_bytes()); // application UEFI
    put(&mut image, o + 70, &0x0100u16.to_le_bytes()); // compatible NX
    put(&mut image, o + 108, &16u32.to_le_bytes()); // répertoires (vides)
    // La section `.text` : lisible, exécutable.
    let h = o + 0xF0;
    put(&mut image, h, b".text\0\0\0");
    put(&mut image, h + 8, &(code.len() as u32).to_le_bytes());
    put(&mut image, h + 12, &0x1000u32.to_le_bytes());
    put(&mut image, h + 16, &0x200u32.to_le_bytes());
    put(&mut image, h + 20, &0x200u32.to_le_bytes());
    put(&mut image, h + 36, &0x6000_0020u32.to_le_bytes());
    put(&mut image, 0x200, &code);
    image
}

fn run(ovmf: &Ovmf, kvm: bool) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("qemu-{kvm}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let image = dir.join("esp.img");
    // Le chemin de démarrage des supports amovibles : OVMF le trouve seul.
    let mut esp = FatImage::new(16 << 20);
    esp.file("EFI/BOOT/BOOTX64.EFI", efi_app(LINE)).unwrap();
    esp.write(&image).unwrap();
    let mut machine = Builder::new(ovmf.clone(), &dir)
        .kvm(kvm)
        .esp(Esp::Image(image.clone()))
        .start()
        .unwrap();
    let timeout = Duration::from_secs(if kvm { 60 } else { 240 });
    if let Err(error) = machine.wait_for(LINE, timeout) {
        panic!("KVM {kvm} : {error}");
    }
    // L'application éteint la machine aussitôt : QEMU finit de lui-même.
    assert_eq!(machine.wait_exit(Duration::from_secs(60)).unwrap(), 0);
    // L'image est relue après l'exécution.
    let bytes = std::fs::read(&image).unwrap();
    assert_eq!(
        read_file(&bytes, "EFI/BOOT/BOOTX64.EFI").unwrap(),
        Some(efi_app(LINE))
    );
}

#[test]
fn an_esp_boots_and_prints_its_line_with_and_without_kvm() {
    let Some(ovmf) = ovmf() else { return };
    if kvm_wanted("GRES_BANC_NO_KVM") {
        run(&ovmf, true);
    } else {
        eprintln!("KVM absent ou refusé : émulation seule");
    }
    run(&ovmf, false);
}

#[test]
fn a_pattern_that_never_comes_times_out_with_the_log() {
    let Some(ovmf) = ovmf() else { return };
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("qemu-delai");
    // Sans ESP, le micrologiciel attend une touche : la machine reste
    // debout.
    let mut machine = Builder::new(ovmf, &dir)
        .kvm(kvm_wanted("GRES_BANC_NO_KVM"))
        .resolution(800, 600)
        .start()
        .unwrap();
    machine
        .wait_for("No bootable option", Duration::from_secs(120))
        .unwrap();
    let started = Instant::now();
    match machine.wait_for("JAMAIS-ECRIT", Duration::from_secs(3)) {
        Err(Error::Timeout {
            waited_for,
            seconds,
            ..
        }) => assert_eq!((waited_for.as_str(), seconds), ("JAMAIS-ECRIT", 3)),
        other => panic!("{other:?}"),
    }
    assert!(started.elapsed() < Duration::from_secs(10));
    // La capture par le moniteur, à la résolution demandée, et pas noire.
    let picture = machine.screenshot(Duration::from_secs(20)).unwrap();
    assert_eq!((picture.width, picture.height), (800, 600));
    let black = Picture::from_ppm(&black_ppm(800, 600)).unwrap();
    assert!(picture.changed(&black).unwrap() > 0, "capture toute noire");
    // La machine lâchée est arrêtée.
    drop(machine);
}
