//! Une machine QEMU q35 lancée et pilotée : console série dans un
//! fichier, moniteur sur l'entrée standard de QEMU, captures d'écran.
//!
//! [`Builder`] décrit la machine (par construction) ; [`Builder::args`]
//! rend la ligne de commande sans rien lancer (essayée sur l'hôte) ;
//! [`Builder::start`] copie les variables d'OVMF dans le dossier de
//! travail et lance QEMU. [`Machine`] attend un motif sur la console avec
//! un délai, attend la fin, envoie touches et souris, capture l'écran ; la
//! machine est arrêtée quand elle est lâchée (jamais de QEMU orphelin).

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::{Error, Ovmf, Picture, Result};

/// Mémoire par défaut, en Mio.
pub const MEMORY_MIB: u32 = 256;
/// Port du périphérique `isa-debug-exit` : écrire `v` y fait finir QEMU
/// avec le code `(v << 1) | 1`.
pub const EXIT_PORT: u16 = 0xF4;
/// Plus long journal série relu.
pub const MAX_LOG: u64 = 4 << 20;
/// Lignes de la fin du journal rendues dans une erreur.
const TAIL_LINES: usize = 30;
/// Intervalle de scrutation.
const STEP: Duration = Duration::from_millis(50);
/// Plus grande capture d'écran relue.
const MAX_PPM: u64 = 3 * (crate::picture::MAX_DIMENSION as u64).pow(2) + 64;

/// Où est l'ESP de la machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Esp {
    /// Un dossier de l'hôte, présenté par QEMU comme un volume FAT
    /// (`fat:rw:`) : pratique, mais ce que l'invité y écrit n'est pas
    /// fidèlement reporté sur l'hôte.
    Dir(PathBuf),
    /// Une image FAT ([`crate::fat`]) : un vrai disque, relu après.
    Image(PathBuf),
}

/// L'hôte offre KVM : `/dev/kvm` s'ouvre en lecture et écriture.
#[must_use]
pub fn kvm_usable() -> bool {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/kvm")
        .is_ok()
}

/// KVM à utiliser : offert par l'hôte, et pas refusé par la variable
/// d'environnement `no_kvm_var` (définie, quelle que soit sa valeur).
#[must_use]
pub fn kvm_wanted(no_kvm_var: &str) -> bool {
    std::env::var_os(no_kvm_var).is_none() && kvm_usable()
}

/// Description d'une machine, par construction.
#[derive(Debug, Clone)]
pub struct Builder {
    ovmf: Ovmf,
    dir: PathBuf,
    memory_mib: u32,
    kvm: bool,
    resolution: Option<(u32, u32)>,
    esp: Option<Esp>,
    nvme: Option<PathBuf>,
    reboot: bool,
    debug_exit: bool,
    extra: Vec<String>,
}

impl Builder {
    /// Une machine q35 de [`MEMORY_MIB`] Mio, sans KVM, sans écran, sans
    /// disque, qui s'arrête au lieu de redémarrer ; fichiers de travail
    /// (variables d'OVMF, journal série, captures) dans `dir`.
    #[must_use]
    pub fn new(ovmf: Ovmf, dir: impl Into<PathBuf>) -> Self {
        Self {
            ovmf,
            dir: dir.into(),
            memory_mib: MEMORY_MIB,
            kvm: false,
            resolution: None,
            esp: None,
            nvme: None,
            reboot: false,
            debug_exit: false,
            extra: Vec::new(),
        }
    }

    /// Mémoire, en Mio.
    #[must_use]
    pub fn memory_mib(mut self, mib: u32) -> Self {
        self.memory_mib = mib;
        self
    }

    /// KVM (processeur de l'hôte) ou émulation (TCG, processeur `max`).
    #[must_use]
    pub fn kvm(mut self, yes: bool) -> Self {
        self.kvm = yes;
        self
    }

    /// Une carte VGA à cette résolution (sinon, aucun écran).
    #[must_use]
    pub fn resolution(mut self, width: u32, height: u32) -> Self {
        self.resolution = Some((width, height));
        self
    }

    /// L'ESP de démarrage.
    #[must_use]
    pub fn esp(mut self, esp: Esp) -> Self {
        self.esp = Some(esp);
        self
    }

    /// Un disque NVMe sur cette image brute (inscriptible par l'invité).
    #[must_use]
    pub fn nvme(mut self, image: impl Into<PathBuf>) -> Self {
        self.nvme = Some(image.into());
        self
    }

    /// Une réinitialisation relance la machine au lieu d'arrêter QEMU.
    #[must_use]
    pub fn reboot(mut self, yes: bool) -> Self {
        self.reboot = yes;
        self
    }

    /// Le périphérique de sortie `isa-debug-exit` au port [`EXIT_PORT`].
    #[must_use]
    pub fn debug_exit(mut self, yes: bool) -> Self {
        self.debug_exit = yes;
        self
    }

    /// Des arguments de QEMU en plus, à la fin.
    #[must_use]
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.extra.push(arg.into());
        self
    }

    /// Dossier de travail.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Copie des variables d'OVMF, refaite à chaque démarrage.
    #[must_use]
    pub fn vars_copy(&self) -> PathBuf {
        self.dir.join("ovmf-vars.fd")
    }

    /// Journal de la console série.
    #[must_use]
    pub fn serial_log(&self) -> PathBuf {
        self.dir.join("serie.log")
    }

    /// Mémoire vidéo d'une carte VGA à `width × height` pixels de 32 bits :
    /// la première puissance de deux de Mio qui les tient, 16 au moins.
    #[must_use]
    pub fn video_mib(width: u32, height: u32) -> u64 {
        let bytes = u64::from(width) * u64::from(height) * 4;
        bytes.div_ceil(1 << 20).next_power_of_two().max(16)
    }

    /// La ligne de commande de `qemu-system-x86_64`, sans rien lancer.
    ///
    /// Pas de pagination à 5 niveaux (`la57=off`) : `-cpu max` l'offre, et
    /// un chargeur qui ne la gère pas refuserait de démarrer. Avec KVM, le
    /// contrôleur d'interruptions est partagé avec QEMU
    /// (`kernel-irqchip=split`) : avec celui du noyau seul, KVM ne réveille
    /// parfois pas un processeur virtuel endormi. Réseau isolé, sans ROM
    /// de démarrage réseau (sans moteur réseau, QEMU gèle parfois au
    /// démarrage du micrologiciel).
    #[must_use]
    pub fn args(&self) -> Vec<String> {
        let mut machine = String::from("q35");
        if self.kvm {
            machine.push_str(",kernel-irqchip=split");
        }
        let mut args = vec!["-machine".to_string(), machine];
        if self.kvm {
            args.extend(["-accel", "kvm", "-cpu", "host,la57=off"].map(String::from));
        } else {
            args.extend(["-accel", "tcg", "-cpu", "max,la57=off"].map(String::from));
        }
        args.extend([
            "-m".to_string(),
            format!("{}M", self.memory_mib),
            "-drive".to_string(),
            format!(
                "if=pflash,format=raw,readonly=on,file={}",
                self.ovmf.code.display()
            ),
            "-drive".to_string(),
            format!("if=pflash,format=raw,file={}", self.vars_copy().display()),
        ]);
        match &self.esp {
            Some(Esp::Dir(dir)) => args.extend([
                "-drive".to_string(),
                format!("format=raw,file=fat:rw:{}", dir.display()),
            ]),
            Some(Esp::Image(image)) => args.extend([
                "-drive".to_string(),
                format!("format=raw,file={}", image.display()),
            ]),
            None => {}
        }
        if let Some(image) = &self.nvme {
            args.extend([
                "-drive".to_string(),
                format!("if=none,id=nvme0,format=raw,file={}", image.display()),
                "-device".to_string(),
                "nvme,serial=silex,drive=nvme0".to_string(),
            ]);
        }
        match self.resolution {
            Some((width, height)) => args.extend([
                "-vga".to_string(),
                "none".to_string(),
                "-device".to_string(),
                format!(
                    "VGA,xres={width},yres={height},vgamem_mb={}",
                    Self::video_mib(width, height)
                ),
            ]),
            None => args.extend(["-vga", "none"].map(String::from)),
        }
        if self.debug_exit {
            args.extend([
                "-device".to_string(),
                format!("isa-debug-exit,iobase={EXIT_PORT:#x},iosize=0x04"),
            ]);
        }
        if !self.reboot {
            args.push("-no-reboot".to_string());
        }
        args.extend(
            [
                "-netdev",
                "user,id=net0,restrict=on",
                "-device",
                "e1000e,netdev=net0,romfile=",
                "-display",
                "none",
                "-monitor",
                "stdio",
                "-serial",
            ]
            .map(String::from),
        );
        args.push(format!("file:{}", self.serial_log().display()));
        args.extend(self.extra.iter().cloned());
        args
    }

    /// Lance la machine.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] : dossier de travail, copie des variables, lancement
    /// de QEMU.
    pub fn start(self) -> Result<Machine> {
        fs::create_dir_all(&self.dir)
            .map_err(|e| Error::io(format!("dossier {}", self.dir.display()), e))?;
        fs::copy(&self.ovmf.vars, self.vars_copy()).map_err(|e| {
            Error::io(
                format!("copie des variables {}", self.ovmf.vars.display()),
                e,
            )
        })?;
        let serial = self.serial_log();
        match fs::remove_file(&serial) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(Error::io(format!("journal {}", serial.display()), e));
            }
            _ => {}
        }
        let mut child = Command::new("qemu-system-x86_64")
            .args(self.args())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Error::io("lancement de qemu-system-x86_64", e))?;
        let monitor = child
            .stdin
            .take()
            .ok_or_else(|| Error::io("moniteur", std::io::Error::other("entrée absente")))?;
        Ok(Machine {
            child,
            monitor,
            serial,
            dir: self.dir,
            status: None,
        })
    }
}

/// Une machine lancée.
#[derive(Debug)]
pub struct Machine {
    child: Child,
    monitor: ChildStdin,
    serial: PathBuf,
    dir: PathBuf,
    status: Option<ExitStatus>,
}

impl Machine {
    /// Journal série écrit jusqu'ici ([`MAX_LOG`] octets au plus).
    #[must_use]
    pub fn log(&self) -> String {
        let mut text = Vec::new();
        if let Ok(file) = fs::File::open(&self.serial) {
            let _ = file.take(MAX_LOG).read_to_end(&mut text);
        }
        String::from_utf8_lossy(&text).into_owned()
    }

    /// Les dernières lignes du journal.
    #[must_use]
    pub fn tail(&self) -> String {
        tail(&self.log(), TAIL_LINES)
    }

    /// QEMU a fini ? (garde son état de sortie)
    fn finished(&mut self) -> Result<Option<ExitStatus>> {
        if self.status.is_none() {
            self.status = self
                .child
                .try_wait()
                .map_err(|e| Error::io("état de QEMU", e))?;
        }
        Ok(self.status)
    }

    /// Attend que le journal série contienne `pattern`.
    ///
    /// # Errors
    ///
    /// [`Error::Timeout`] après `timeout`, [`Error::Ended`] si QEMU finit
    /// avant.
    pub fn wait_for(&mut self, pattern: &str, timeout: Duration) -> Result<()> {
        let end = Instant::now() + timeout;
        loop {
            if self.log().contains(pattern) {
                return Ok(());
            }
            if let Some(status) = self.finished()? {
                // Le journal a pu être complété entre les deux lectures.
                if self.log().contains(pattern) {
                    return Ok(());
                }
                return Err(Error::Ended {
                    waited_for: pattern.to_string(),
                    status: status.to_string(),
                    tail: self.tail(),
                });
            }
            if Instant::now() >= end {
                return Err(Error::Timeout {
                    waited_for: pattern.to_string(),
                    seconds: timeout.as_secs(),
                    tail: self.tail(),
                });
            }
            sleep(STEP);
        }
    }

    /// Attend que QEMU finisse de lui-même ; rend son code de sortie (−1
    /// s'il a été tué par un signal).
    ///
    /// # Errors
    ///
    /// [`Error::Timeout`] après `timeout`.
    pub fn wait_exit(&mut self, timeout: Duration) -> Result<i32> {
        let end = Instant::now() + timeout;
        loop {
            if let Some(status) = self.finished()? {
                return Ok(status.code().unwrap_or(-1));
            }
            if Instant::now() >= end {
                return Err(Error::Timeout {
                    waited_for: "la fin de QEMU".to_string(),
                    seconds: timeout.as_secs(),
                    tail: self.tail(),
                });
            }
            sleep(STEP);
        }
    }

    /// Envoie une commande au moniteur de QEMU.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] si QEMU ne l'entend plus.
    pub fn monitor(&mut self, command: &str) -> Result<()> {
        writeln!(self.monitor, "{command}")
            .and_then(|()| self.monitor.flush())
            .map_err(|e| Error::io(format!("moniteur : {command}"), e))
    }

    /// Appuie et relâche une touche (nom du moniteur : `a`, `ret`,
    /// `shift-a`, `meta_l`…) ; `sendkey` la tient 100 ms, la suivante
    /// part après.
    ///
    /// # Errors
    ///
    /// Voir [`Self::monitor`].
    pub fn key(&mut self, name: &str) -> Result<()> {
        self.monitor(&format!("sendkey {name}"))?;
        sleep(Duration::from_millis(200));
        Ok(())
    }

    /// Déplace la souris de `(dx, dy)` points, par pas de 100 au plus (la
    /// souris PS/2 de QEMU porte 127 points par paquet, quatre paquets en
    /// file).
    ///
    /// # Errors
    ///
    /// Voir [`Self::monitor`].
    pub fn mouse_move(&mut self, dx: i32, dy: i32) -> Result<()> {
        for (x, y) in mouse_steps(dx, dy) {
            self.monitor(&format!("mouse_move {x} {y}"))?;
            sleep(Duration::from_millis(40));
        }
        Ok(())
    }

    /// Enfonce (`true`) ou relâche le bouton gauche.
    ///
    /// # Errors
    ///
    /// Voir [`Self::monitor`].
    pub fn mouse_left(&mut self, pressed: bool) -> Result<()> {
        self.monitor(&format!("mouse_button {}", u8::from(pressed)))?;
        sleep(STEP);
        Ok(())
    }

    /// Capture l'écran (`screendump`), dans `timeout`.
    ///
    /// # Errors
    ///
    /// [`Error::Timeout`] si la capture ne vient pas, [`Error::Io`].
    pub fn screenshot(&mut self, timeout: Duration) -> Result<Picture> {
        let path = self.dir.join("ecran.ppm");
        match fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(Error::io(format!("capture {}", path.display()), e));
            }
            _ => {}
        }
        self.monitor(&format!("screendump {}", path.display()))?;
        let end = Instant::now() + timeout;
        loop {
            sleep(STEP);
            // Fichier ordinaire de taille bornée, complet quand il se lit.
            let ready =
                fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= MAX_PPM);
            if ready
                && let Ok(bytes) = fs::read(&path)
                && let Ok(picture) = Picture::from_ppm(&bytes)
            {
                return Ok(picture);
            }
            if Instant::now() >= end {
                return Err(Error::Timeout {
                    waited_for: "la capture d'écran".to_string(),
                    seconds: timeout.as_secs(),
                    tail: self.tail(),
                });
            }
        }
    }

    /// Arrête QEMU (`quit`, puis tué s'il traîne) et attend sa fin.
    pub fn stop(&mut self) {
        if self.status.is_some() {
            return;
        }
        let _ = self.monitor("quit");
        let end = Instant::now() + Duration::from_secs(3);
        while Instant::now() < end {
            if let Ok(Some(status)) = self.child.try_wait() {
                self.status = Some(status);
                return;
            }
            sleep(STEP);
        }
        let _ = self.child.kill();
        self.status = self.child.wait().ok();
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Les pas d'un déplacement de souris : 100 points au plus par axe.
#[must_use]
pub fn mouse_steps(mut dx: i32, mut dy: i32) -> Vec<(i32, i32)> {
    const MOUSE_STEP: i32 = 100;
    let mut steps = Vec::new();
    while dx != 0 || dy != 0 {
        let x = dx.clamp(-MOUSE_STEP, MOUSE_STEP);
        let y = dy.clamp(-MOUSE_STEP, MOUSE_STEP);
        steps.push((x, y));
        dx -= x;
        dy -= y;
    }
    steps
}

/// Les `lines` dernières lignes de `text`.
#[must_use]
pub fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}
