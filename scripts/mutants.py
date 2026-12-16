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
    (*GPT, "if raw.first > raw.last || raw.first < self.usable.0 || raw.last > self.usable.1 {", "if raw.first < self.usable.0 || raw.last > self.usable.1 {"),
    (*GPT, "if raw.first > raw.last || raw.first < self.usable.0 || raw.last > self.usable.1 {", "if raw.first > raw.last || raw.first < self.usable.0.saturating_sub(1) || raw.last > self.usable.1 {"),
    (*GPT, "if raw.first > raw.last || raw.first < self.usable.0 || raw.last > self.usable.1 {", "if raw.first > raw.last || raw.first < self.usable.0 || raw.last > self.usable.1.saturating_add(1) {"),
    (*GPT, "if kind.0 == [0; 16] {", "if false {"),
    (*GPT, "first: u64_at(entry, 32)?,", "first: u64_at(entry, 40)?,"),
    # --- gres-gpt : partitions
    (*GPT, "if found.is_some() {", "if false {"),
    (*GPT, "if partition.kind == kind && partition.unique == unique {", "if partition.kind == kind {"),
    (*GPT, "if partition.kind == kind && partition.unique == unique {", "if partition.unique == unique {"),
    (*GPT, "self.index = index.saturating_add(1);", "self.index = index;"),
    (*GPT, "entry.get(56..ENTRY_BYTES)", "entry.get(58..ENTRY_BYTES)"),
    (*GPT, "unique: Guid(bytes_at(entry, 16)?)", "unique: Guid(bytes_at(entry, 0)?)"),
    (*GPT, "sectors: raw.last.saturating_sub(raw.first).saturating_add(1),", "sectors: raw.last.saturating_sub(raw.first),"),
    (*GPT, ".unwrap_or(NAME_UNITS);", ".unwrap_or(0);"),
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
    (*GPT, "if raw.first > raw.last || raw.first < self.usable.0 || raw.last > self.usable.1 {", "if raw.first > raw.last || raw.last > self.usable.1 {"),
    (*GPT, "if raw.first > raw.last || raw.first < self.usable.0 || raw.last > self.usable.1 {", "if raw.first > raw.last || raw.first < self.usable.0 {"),
    (*GPT, "if start <= last && first <= end {", "if start < last && first <= end {"),
    (*GPT, "if start <= last && first <= end {", "if start <= last && first < end {"),
    (*GPT, "if start <= last && first <= end {", "if first <= end {"),
    (*GPT, "if start <= last && first <= end {", "if start <= last {"),
    (*GPT, "            self.extent(entry)?;\n", ""),
    (*GPT, "            self.extent(entry)?;\n", "            let _ = self.extent(entry);\n"),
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
