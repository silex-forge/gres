#!/usr/bin/env python3
"""Mutants écrits à la main : chaque défaut injecté doit faire échouer les
essais de sa brique (sur le modèle de Quartz et d'Onyx).

Chaque mutant retire ou fausse un contrôle précis (une borne, un refus, un
champ). Il est joué sur une **copie** des sources, dans `target/mutants/` :
l'arbre de travail n'est jamais modifié, même si le script est interrompu.

La porte échoue si un mutant survit (les essais ne voient pas le défaut),
si son motif n'est plus dans les sources (la liste est périmée) ou s'il ne
compile pas (ce n'est pas un mutant).

Ce que cela vaut : les contrôles listés ici sont tenus par un essai. Ce que
cela ne vaut pas : la liste est écrite à la main, ce n'est pas une mutation
systématique de tout le code.

Usage : mutants.py [brique…]   (toutes sans argument)

Mémoire : les essais d'un mutant tournent avec un plafond d'espace
d'adressage (un mutant qui retire une borne doit échouer vite, pas remplir
la machine) et un délai.
"""
import os
import pathlib
import resource
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
WORK = ROOT / "target" / "mutants"
TREE = WORK / "tree"
# Plafond d'espace d'adressage des essais d'un mutant, et délai.
ADDRESS_SPACE = 3 << 30
TIMEOUT_SECONDS = 600

GPT = ("gres-gpt", "src/lib.rs")
CRC = ("gres-crc32", "src/lib.rs")
SECU = ("gres-secu", "src/lib.rs")
ESSAI_DISK = ("gres-essai", "src/disk.rs")
BANC_FAT = ("gres-banc", "src/fat.rs")
BANC_PICTURE = ("gres-banc", "src/picture.rs")
BANC_DISK = ("gres-banc", "src/disk.rs")

# (brique, fichier, texte d'origine, texte muté). Le texte d'origine doit
# apparaître une seule fois dans le fichier.
MUTANTS = [
    # --- gres-crc32
    (*CRC, "const POLYNOMIAL: u32 = 0xEDB8_8320;", "const POLYNOMIAL: u32 = 0xEDB8_8321;"),
    (*CRC, "Self(u32::MAX)", "Self(0)"),
    (*CRC, "crc ^= u32::from(byte);", "crc = u32::from(byte);"),
    (*CRC, "for _ in 0..8 {", "for _ in 0..7 {"),
    (*CRC, "let mask = (crc & 1).wrapping_neg();", "let mask = crc & 1;"),
    (*CRC, "crc = (crc >> 1) ^ (POLYNOMIAL & mask);", "crc = (crc << 1) ^ (POLYNOMIAL & mask);"),
    (*CRC, "        !self.0\n", "        self.0\n"),
    (*CRC, "        self.0 = crc;\n", ""),
    # --- gres-gpt : lecture par le disque
    (*GPT, "sector_size == 512 || sector_size == 4096", "sector_size == 512 || sector_size == 4096 || sector_size == 1024"),
    (*GPT, "    if !supported(sector_size) {\n        return Err(Error::SectorSize.into());", "    if false {\n        return Err(Error::SectorSize.into());"),
    (*GPT, "if disk_sectors < 2 {", "if disk_sectors < 1 {"),
    (*GPT, ".and_then(|sectors| sectors.checked_mul(sector_size))", ".and_then(|sectors| sectors.checked_mul(512))"),
    (*GPT, "dev.read_sectors(header.entries_lba, entries)", "dev.read_sectors(2, entries)"),
    # --- gres-gpt : en-tête
    (*GPT, "if sector.get(..8) != Some(b\"EFI PART\") || u32_at(sector, 8) != Some(REVISION) {", "if sector.get(..8) != Some(b\"EFI PART\") {"),
    (*GPT, "if sector.get(..8) != Some(b\"EFI PART\") || u32_at(sector, 8) != Some(REVISION) {", "if u32_at(sector, 8) != Some(REVISION) {"),
    (*GPT, ".filter(|size| (HEADER_BYTES..=sector_size).contains(size))", ".filter(|size| (HEADER_BYTES..sector_size).contains(size))"),
    (*GPT, ".filter(|size| (HEADER_BYTES..=sector_size).contains(size))", ".filter(|size| (91..=sector_size).contains(size))"),
    (*GPT, "sum.update(&[0; 4]);", "sum.update(&[0; 3]);"),
    (*GPT, "sum.update(sector.get(20..size).ok_or(Error::Header)?);", "sum.update(sector.get(20..HEADER_BYTES).ok_or(Error::Header)?);"),
    (*GPT, "if Some(sum.finish()) != u32_at(sector, 16) {", "if false {"),
    (*GPT, "(field(24)?, field(40)?, field(48)?, field(72)?)", "(field(24)?, field(48)?, field(40)?, field(72)?)"),
    (*GPT, "!(1..=MAX_ENTRIES).contains(&count)", "!(0..=MAX_ENTRIES).contains(&count)"),
    (*GPT, "!(1..=MAX_ENTRIES).contains(&count)", "!(1..MAX_ENTRIES).contains(&count)"),
    (*GPT, "matches!(entry_size, ENTRY_BYTES | 256 | ENTRY_BYTES_MAX)", "matches!(entry_size, ENTRY_BYTES | ENTRY_BYTES_MAX)"),
    (*GPT, "matches!(entry_size, ENTRY_BYTES | 256 | ENTRY_BYTES_MAX)", "matches!(entry_size, ENTRY_BYTES | 256)"),
    (*GPT, "matches!(entry_size, ENTRY_BYTES | 256 | ENTRY_BYTES_MAX)", "matches!(entry_size, ENTRY_BYTES | 256 | ENTRY_BYTES_MAX | 1024)"),
    (*GPT, "entries_crc: u32_at(sector, 88)", "entries_crc: u32_at(sector, 84)"),
    (*GPT, "if own != 1\n", "if own > 2\n"),
    (*GPT, "            || disk_sectors.checked_mul(sector_size as u64).is_none()\n", ""),
    (*GPT, "            || entries_lba < 2\n", ""),
    (*GPT, "entries_end.is_none_or(|end| end > first)", "entries_end.is_some_and(|end| end > first)"),
    (*GPT, "entries_end.is_none_or(|end| end > first)", "entries_end.is_none_or(|end| end > first.saturating_add(1))"),
    (*GPT, "            || first > last\n", ""),
    (*GPT, "|| last >= disk_sectors", "|| last > disk_sectors"),
    (*GPT, "(self.count as usize).saturating_mul(self.entry_size)", "(self.count as usize).saturating_mul(ENTRY_BYTES)"),
    (*GPT, ".div_ceil(self.sector_size as u64)", "/ (self.sector_size as u64)"),
    # --- gres-gpt : entrées
    (*GPT, "let bytes = entries.get(..self.table_bytes()).ok_or(Error::Short)?;", "let bytes = entries;"),
    (*GPT, "if gres_crc32::crc32(bytes) != self.entries_crc {", "if false {"),
    (*GPT, ".skip(rank.saturating_add(1))", ".skip(rank)"),
    (*GPT, ".skip(rank.saturating_add(1))", ".skip(rank.saturating_add(2))"),
    (*GPT, "if kind.0 == [0; 16] {", "if false {"),
    (*GPT, "first: u64_at(entry, 32)?,", "first: u64_at(entry, 40)?,"),
    # --- gres-gpt : partitions
    (*GPT, "if found.is_some() {", "if false {"),
    (*GPT, "if partition.kind == kind && partition.unique == unique {", "if partition.kind == kind {"),
    (*GPT, "if partition.kind == kind && partition.unique == unique {", "if partition.unique == unique {"),
    (*GPT, "self.index = index.saturating_add(1);", "self.index = index;"),
    (*GPT, "entry.get(56..ENTRY_BYTES)", "entry.get(58..ENTRY_BYTES)"),
    (*GPT, "if count == 0 || end > self.sectors {", "if end > self.sectors {"),
    (*GPT, "if count == 0 || end > self.sectors {", "if count == 0 || end >= self.sectors {"),
    (*GPT, "        self.first.checked_add(lba)\n", "        Some(self.first.wrapping_add(lba))\n"),
    (*GPT, "    a0, a1, a2, a3, b0, b1, c0, c1, d0,", "    a0, a1, a2, a3, b1, b0, c0, c1, d0,"),
    (*GPT, "let end = lba.checked_add(count)?;", "let end = lba.wrapping_add(count);"),
    (*GPT, "if count == 0 || end > self.sectors {", "if count == 0 || end > self.sectors.saturating_add(1) {"),
    (*GPT, "        self.first.checked_add(lba)\n", "        Some(lba)\n"),
    (*GPT, ".filter(|size| (HEADER_BYTES..=sector_size).contains(size))", ".filter(|size| (0..=sector_size).contains(size))"),
    (*GPT, ".skip(rank.saturating_add(1))", ".skip(usize::MAX)"),
    (*GPT, "                if found.is_some() {\n                    return Err(Error::Ambiguous);\n                }\n", ""),
    (*GPT, "            self.extent(entry)?;\n", ""),
    (*GPT, "            self.extent(entry)?;\n", "            let _ = self.extent(entry);\n"),
    # gres-gpt s'appuie sur gres-secu : chaque appel est tenu par un essai.
    (*GPT, ".and_then(|span| span.within(&usable))", ".and_then(Ok)"),
    (*GPT, "if span.overlaps(&other) {", "if false {"),
    (*GPT, "if span.overlaps(&other) {", "if span.contains_span(&other) {"),
    (*GPT, "sectors: raw.span().ok()?.len(),", "sectors: raw.span().ok()?.len() - 1,"),
    (*GPT, "unique: Guid(array_at(entry, 16).ok()?)", "unique: Guid(array_at(entry, 0).ok()?)"),
    (*GPT, "gres_secu::utf16_until_nul(&self.name)", "&self.name"),
    (*GPT, "let usable = Span::inclusive(self.usable.0, self.usable.1)", "let usable = Span::inclusive(self.usable.0, self.usable.1.saturating_add(1))"),
    (*GPT, "let usable = Span::inclusive(self.usable.0, self.usable.1)", "let usable = Span::inclusive(self.usable.0.saturating_sub(1), self.usable.1)"),
    (*GPT, "fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {\n    u32_le_at(bytes, at).ok()", "fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {\n    gres_secu::u32_be_at(bytes, at).ok()"),
    # gres-secu
    (*SECU, "    match a.checked_add(b) {", "    match Some(a.wrapping_add(b)) {"),
    (*SECU, "    match a.checked_mul(b) {", "    match Some(a.wrapping_mul(b)) {"),
    (*SECU, "    match a.checked_sub(b) {", "    match Some(a.wrapping_sub(b)) {"),
    (*SECU, "if !align.is_power_of_two() || value & (align.wrapping_sub(1)) != 0 {", "if value & (align.wrapping_sub(1)) != 0 {"),
    (*SECU, "if !align.is_power_of_two() || value & (align.wrapping_sub(1)) != 0 {", "if !align.is_power_of_two() {"),
    (*SECU, "        Some(raised) => Ok(raised & !mask),", "        Some(raised) => Ok(raised),"),
    (*SECU, "    match value.checked_add(mask) {", "    match value.checked_add(mask.saturating_sub(1)) {"),
    (*SECU, "        Some(end) if end <= len => Ok(at..end),", "        Some(end) => Ok(at..end),"),
    (*SECU, "        Some(end) if end <= len => Ok(at..end),", "        Some(end) if end < len => Ok(at..end),"),
    (*SECU, "        self.remaining() == 0", "        self.remaining() == 1"),
    (*SECU, "        if self.bytes.get(range.clone()) != Some(expected) {", "        if false {"),
    (*SECU, "        if first > last {", "        if first >= last {"),
    (*SECU, "        if first > last {", "        if false {"),
    (*SECU, "        match last.checked_add(1) {", "        match Some(last.wrapping_add(1)) {"),
    (*SECU, "        self.end.saturating_sub(self.start)", "        self.end.saturating_sub(self.start).saturating_add(1)"),
    (*SECU, "        self.start >= self.end", "        self.start > self.end"),
    (*SECU, "        self.start <= position && position < self.end", "        self.start <= position && position <= self.end"),
    (*SECU, "        self.start <= position && position < self.end", "        self.start < position && position < self.end"),
    (*SECU, "        self.start <= other.start && other.end <= self.end", "        self.start <= other.start"),
    (*SECU, "        self.start <= other.start && other.end <= self.end", "        other.end <= self.end"),
    (*SECU, "!self.is_empty() && !other.is_empty() && self.start < other.end && other.start < self.end", "self.start < other.end && other.start < self.end"),
    (*SECU, "!self.is_empty() && !other.is_empty() && self.start < other.end && other.start < self.end", "!self.is_empty() && !other.is_empty() && self.start <= other.end && other.start < self.end"),
    (*SECU, "!self.is_empty() && !other.is_empty() && self.start < other.end && other.start < self.end", "!self.is_empty() && !other.is_empty() && self.start < other.end"),
    (*SECU, "        if limit.contains_span(&self) {", "        if true {"),
    (*SECU, "        let later = spans.get(i.saturating_add(1)..)?;", "        let later = spans.get(i..)?;"),
    (*SECU, "        Some((i, i.saturating_add(1).saturating_add(j)))", "        Some((i, i.saturating_add(j)))"),
    (*SECU, "    if !bytes.len().is_multiple_of(2) {", "    if false {"),
    (*SECU, "        .position(|&unit| unit == 0)", "        .position(|&unit| unit == 1)"),
    (*SECU, "        .unwrap_or(units.len());", "        .unwrap_or(0);"),
    (*SECU, "    if len > max {", "    if len > max.saturating_add(1) {"),
    (*SECU, "    let len = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());", "    let len = bytes.len();"),
    (*SECU, "        match self.left.checked_sub(n) {", "        match Some(self.left.saturating_sub(n)) {"),
    (*SECU, "                self.left = left;", "                self.left = self.left;"),
    (*SECU, "        if self.level >= self.max {", "        if self.level > self.max {"),
    (*SECU, "            level: self.level.saturating_add(1),", "            level: self.level,"),
    # gres-essai : le faux disque doit refuser, tomber en panne et compter.
    (*ESSAI_DISK, ".is_some_and(|end| end <= self.blocks),", ".is_some_and(|end| end <= self.blocks + 1),"),
    (*ESSAI_DISK, "if self.fail_call == Some(call) || touched {", "if touched {"),
    (*ESSAI_DISK, "if self.fail_call == Some(call) || touched {", "if self.fail_call == Some(call) {"),
    (*ESSAI_DISK, "        self.flushes += 1;", ""),
    # gres-banc : ce qu'il relit de l'invité, et les disques qu'il refuse.
    (*BANC_FAT, "            if chain.len() > self.clusters {", "            if false {"),
    (*BANC_FAT, "        if cluster < 0xFFF8 && !chain.is_empty() {", "        if false {"),
    (*BANC_PICTURE, "        if data.len() != len {", "        if data.len() < len {"),
    (*BANC_PICTURE, "        if x >= self.width || y >= self.height {", "        if x > self.width || y >= self.height {"),
    (*BANC_PICTURE, "        if !(1..=MAX_DIMENSION).contains(&width) || !(1..=MAX_DIMENSION).contains(&height) {", "        if !(0..=MAX_DIMENSION).contains(&width) || !(1..=MAX_DIMENSION).contains(&height) {"),
    (*BANC_PICTURE, "        if (self.width, self.height) != (other.width, other.height) {", "        if false {"),
    (*BANC_DISK, "        if part.first < FIRST_USABLE || last > self.last_usable() {", "        if last > self.last_usable() {"),
    (*BANC_DISK, "        if part.first < FIRST_USABLE || last > self.last_usable() {", "        if part.first < FIRST_USABLE {"),
    (*BANC_DISK, "            .any(|p| part.first < p.first + p.sectors && p.first < part.first + part.sectors)", "            .any(|p| part.first < p.first + p.sectors && p.first < part.first)"),
    (*BANC_DISK, "        if part.name.encode_utf16().count() > 36 {", "        if part.name.encode_utf16().count() > 37 {"),
    (*BANC_DISK, "        if part.content.len() as u64 > part.sectors * SECTOR {", "        if false {"),
]


def cargo(arguments, limited=False):
    """Lance cargo dans la copie ; `limited` plafonne l'espace d'adressage.
    Rend le code de sortie, ou `None` si le délai est dépassé."""
    env = dict(os.environ)
    env["CARGO_TARGET_DIR"] = str(WORK / "target")
    env["CARGO_INCREMENTAL"] = "0"

    def limit():
        resource.setrlimit(resource.RLIMIT_AS, (ADDRESS_SPACE, ADDRESS_SPACE))

    try:
        done = subprocess.run(
            ["cargo", *arguments, "--locked", "--offline"],
            cwd=TREE,
            env=env,
            capture_output=True,
            text=True,
            timeout=TIMEOUT_SECONDS,
            preexec_fn=limit if limited else None,
        )
    except subprocess.TimeoutExpired:
        return None
    return done.returncode


def copy_tree():
    if TREE.exists():
        shutil.rmtree(TREE)
    TREE.mkdir(parents=True)
    for name in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "clippy.toml"):
        shutil.copy2(ROOT / name, TREE / name)
    shutil.copytree(ROOT / "crates", TREE / "crates")


def main() -> int:
    only = sys.argv[1:]
    copy_tree()
    failures = []
    played = 0
    for crate, relative, old, new in MUTANTS:
        if only and crate not in only:
            continue
        muted = " ".join(new.split())[:40]
        label = f"{crate} {relative} : {old.strip().splitlines()[0][:60]} → {muted}"
        path = TREE / "crates" / crate / relative
        text = path.read_text()
        if text.count(old) != 1:
            print(f"ABSENT       {label} ({text.count(old)} fois)", flush=True)
            failures.append(label)
            continue
        played += 1
        path.write_text(text.replace(old, new))
        try:
            built = cargo(["test", "-q", "-p", crate, "--no-run"])
            if built != 0:
                # Un délai dépassé à la compilation (hôte chargé) n'est pas
                # une erreur de cette liste : les deux se disent à part, et
                # les deux comptent en défaut.
                verdict = "DÉLAI DÉPASSÉ À LA COMPILATION" if built is None else "NE COMPILE PAS"
                print(f"{verdict} {label}", flush=True)
                failures.append(label)
                continue
            # Un mutant dont les essais ne finissent pas est vu : le délai
            # le tue.
            killed = cargo(["test", "-q", "-p", crate], limited=True) != 0
        finally:
            path.write_text(text)
        print(("tué          " if killed else "SURVIT       ") + label, flush=True)
        if not killed:
            failures.append(label)
    print(f"{played} mutants joués, {len(failures)} en défaut")
    return 1 if failures or played == 0 else 0


if __name__ == "__main__":
    sys.exit(main())
