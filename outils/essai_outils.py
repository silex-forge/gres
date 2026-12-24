#!/usr/bin/env python3
"""Essais des outils communs (`porte.py`, `mutants.py`) : leurs règles,
sans lancer cargo. `python3 -I outils/essai_outils.py` depuis la racine
d'un dépôt ; fichiers de travail dans `target/essai-outils/`."""
import contextlib
import io
import pathlib
import shutil
import sys
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import mutants  # noqa: E402
import porte  # noqa: E402

WORK = pathlib.Path.cwd() / "target" / "essai-outils"


def scratch(name):
    folder = WORK / name
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    return folder


def refused(test, function, *args):
    """`function(*args)` fait échouer la porte (message tu)."""
    with contextlib.redirect_stderr(io.StringIO()), test.assertRaises(SystemExit):
        function(*args)


def package(name="gres-x", deps=(), targets=None, metadata=None):
    return {
        "name": name,
        "dependencies": list(deps),
        "targets": targets or [],
        "metadata": metadata,
        "features": {},
    }


class Porte(unittest.TestCase):
    def test_sizes(self):
        self.assertEqual(porte.size("3G"), 3 << 30)
        self.assertEqual(porte.size("512M"), 512 << 20)
        self.assertEqual(porte.size("4K"), 4096)
        self.assertEqual(porte.size(1234), 1234)

    def test_config_defaults_and_overrides(self):
        folder = scratch("config")
        (folder / "porte.toml").write_text('[porte]\nmiri_plafond = 60\ndependances = ["onyx-"]\n')
        config = porte.load_config(folder / "porte.toml")
        self.assertEqual(config["miri_plafond"], 60)
        self.assertEqual(config["dependances"], ["onyx-"])
        self.assertEqual(config["cible_sans_std"], "x86_64-unknown-none")
        self.assertEqual(config["miri_taches"], 2)
        self.assertEqual(config["mutants"], {})
        self.assertEqual(config["unsafe"], [])

    def test_only_allowed_path_dependencies(self):
        ok = package(deps=[{"name": "gres-secu", "path": "/r/crates/gres-secu"}])
        porte.check_dependencies("gres-x", ok, ["gres-"])
        for bad in (
            package(deps=[{"name": "gres-secu", "path": None}]),  # du registre
            package(deps=[{"name": "serde", "path": "/r/serde"}]),  # tierce
            package(targets=[{"kind": ["custom-build"], "src_path": "build.rs"}]),
            # Le `core` de std, mais obligatoire, ou sous un autre nom.
            package(deps=[{"name": "rustc-std-workspace-core", "path": None,
                           "optional": False, "rename": "core"}]),
            package(deps=[{"name": "rustc-std-workspace-core", "path": None,
                           "optional": True, "rename": None}]),
        ):
            refused(self, porte.check_dependencies, "gres-x", bad, ["gres-"])
        std_core = {"name": "rustc-std-workspace-core", "path": None,
                    "optional": True, "rename": "core", "kind": None,
                    "req": "^1.0.0",
                    "source": "registry+https://github.com/rust-lang/crates.io-index"}
        porte.check_dependencies("gres-x", package(deps=[std_core]), ["gres-"])
        # Même nom et renommage, mais autre version, autre source, ou en
        # dépendance d'essai.
        for change in ({"req": "*"}, {"source": "git+https://example.org/core"},
                       {"source": None}, {"kind": "dev"}):
            bad = package(deps=[{**std_core, **change}])
            refused(self, porte.check_dependencies, "gres-x", bad, ["gres-"])

    def test_std_core_lock(self):
        folder = scratch("verrou")
        lock = folder / "Cargo.lock"
        entry = ('[[package]]\nname = "rustc-std-workspace-core"\nversion = "{v}"\n'
                 'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
                 'checksum = "{c}"\n')
        good = porte.STD_CORE_LOCK
        lock.write_text(entry.format(v=good[0], c=good[1]))
        porte.check_std_core_lock(lock)
        lock.write_text("version = 4\n")
        porte.check_std_core_lock(lock)
        for v, c in ((good[0], "00" * 32), ("1.0.2", good[1])):
            lock.write_text(entry.format(v=v, c=c))
            refused(self, porte.check_std_core_lock, lock)

    def test_headers(self):
        folder = scratch("en-tetes")
        lib = folder / "lib.rs"
        target = [{"kind": ["lib"], "src_path": str(lib)}]
        lib.write_text("#![no_std]\n#![forbid(unsafe_code)]\n")
        porte.check_headers("gres-x", package(targets=target))
        lib.write_text("#![forbid(unsafe_code)]\n")
        refused(self, porte.check_headers, "gres-x", package(targets=target))
        # Une brique de l'hôte n'a pas à être sans std, mais reste sans unsafe.
        host = package(targets=target, metadata={"gres": {"hote": True}})
        porte.check_headers("gres-x", host)
        lib.write_text("#![no_std]\n")
        refused(self, porte.check_headers, "gres-x", host)
        # Un en-tête commenté ne compte pas.
        lib.write_text("// #![no_std]\n// #![forbid(unsafe_code)]\n")
        refused(self, porte.check_headers, "gres-x", package(targets=target))

    def test_unsafe_only_in_the_declared_files(self):
        folder = scratch("unsafe-borne")
        lib, raw, other = folder / "lib.rs", folder / "raw.rs", folder / "other.rs"
        target = [{"kind": ["lib"], "src_path": str(lib)}]
        bounded = package(targets=target, metadata={"gres": {"unsafe": ["raw.rs"]}})
        listed = ["gres-x"]
        header = "#![no_std]\n#![deny(unsafe_code)]\nmod raw;\n"
        raw.write_text("pub fn f(p: *mut u8) { unsafe { p.write_volatile(0) } }\n")
        other.write_text("// le mot unsafe dans un commentaire ne compte pas\n")
        lib.write_text(header)
        porte.check_headers("gres-x", bounded, listed)
        # La brique doit être nommée dans `porte.toml` : elle ne s'accorde
        # pas le droit toute seule.
        refused(self, porte.check_headers, "gres-x", bounded, [])
        refused(self, porte.check_headers, "gres-x", bounded, ["gres-y"])
        # `forbid` reste exigé d'une brique qui ne déclare rien.
        refused(self, porte.check_headers, "gres-x", package(targets=target), listed)
        # Sans `deny` en tête, ou avec un `deny` dans un commentaire de
        # bloc : refusé.
        lib.write_text("#![no_std]\nmod raw;\n")
        refused(self, porte.check_headers, "gres-x", bounded, listed)
        lib.write_text("#![no_std]\n/*\n#![deny(unsafe_code)]\n*/\nmod raw;\n")
        refused(self, porte.check_headers, "gres-x", bounded, listed)
        lib.write_text(header)
        # `unsafe` hors des fichiers déclarés : refusé, comme une levée de
        # l'interdit, même derrière un `//` de chaîne ou un commentaire de
        # bloc refermé.
        for hidden in (
            "pub fn g(p: *mut u8) { unsafe { p.write(0) } }\n",
            "#![allow(unsafe_code)]\n",
            'const S: &str = "//"; #[allow(unsafe_code)] unsafe fn f() {}\n',
            "/* // */ unsafe fn f() {}\n",
            "const C: char = '\"'; // unsafe \" ; unsafe fn f() {}\nunsafe fn g() {}\n",
            'const R: &str = r#"//"#; unsafe fn f() {}\n',
            # Du code amené d'ailleurs, que la porte ne lirait pas.
            'include!("fragment.inc");\n',
            '#[path = "../ailleurs/x.rs"]\nmod x;\n',
            '#[cfg_attr(all(), path = "../ailleurs/x.rs")]\nmod x;\n',
        ):
            other.write_text(hidden)
            refused(self, porte.check_headers, "gres-x", bounded, listed)
        # Le mot dans une chaîne ou un commentaire n'est pas du code.
        other.write_text('const S: &str = "unsafe include!( #[path = ";\n/* unsafe */\n')
        porte.check_headers("gres-x", bounded, listed)
        # Un fichier déclaré n'amène pas non plus de code d'ailleurs.
        raw.write_text('include!("fragment.inc");\n')
        refused(self, porte.check_headers, "gres-x", bounded, listed)
        raw.write_text("pub fn f(p: *mut u8) { unsafe { p.write_volatile(0) } }\n")
        other.write_text("")
        # Un fichier déclaré qui n'existe pas, ou une liste vide : refusé.
        missing = package(targets=target, metadata={"gres": {"unsafe": ["absent.rs"]}})
        refused(self, porte.check_headers, "gres-x", missing, listed)
        empty = package(targets=target, metadata={"gres": {"unsafe": []}})
        refused(self, porte.check_headers, "gres-x", empty, listed)
        # Un fichier déclaré hors du dossier des sources : refusé.
        outside = package(targets=target, metadata={"gres": {"unsafe": ["../raw.rs"]}})
        refused(self, porte.check_headers, "gres-x", outside, listed)

    def test_code_only_drops_comments_and_literals(self):
        code = porte.code_only
        self.assertEqual(code("a // b\nc"), "a \nc")
        self.assertEqual(code("a /* b /* c */ d */ e"), "a  e")
        self.assertEqual(code('x = "// \\" unsafe"; y'), 'x = ""; y')
        self.assertEqual(code('x = r##"a "# // b"##; y'), 'x = ""; y')
        self.assertEqual(code("x = b'\\''; y = '/'; z"), "x = ''; y = ''; z")
        # Une durée de vie n'est pas un caractère : le code qui suit reste.
        self.assertEqual(code("fn f<'a>(x: &'a str) { unsafe {} }"),
                         "fn f<'a>(x: &'a str) { unsafe {} }")
        # Un commentaire de bloc garde ses fins de ligne (numéros justes).
        self.assertEqual(code("a /* b\nc */ d"), "a \n d")

    def test_tests_run_without_features_then_with_all(self):
        # Une brique à fonctionnalités est essayée nue, puis avec toutes ;
        # sans fonctionnalité, les deux passes seraient la même.
        self.assertEqual(porte.test_passes({"default": [], "alloc": []}),
                         [["--no-default-features"], ["--all-features"]])
        self.assertEqual(porte.test_passes({}), [["--all-features"]])
        self.assertEqual(porte.test_passes({"default": []}), [["--all-features"]])

    def test_settings(self):
        self.assertFalse(porte.is_host(package()))
        self.assertTrue(porte.is_host(package(metadata={"gres": {"hote": True}})))
        self.assertEqual(porte.settings(package(metadata={"gres": {"miri": False}}))["miri"], False)

    def test_tranches_cover_every_test_once(self):
        work = list(range(11))
        for count in (1, 2, 3, 7, 11, 12):
            seen = []
            for index in range(1, count + 1):
                seen += porte.in_tranche(work, index, count)
            self.assertEqual(sorted(seen), work, count)
        self.assertEqual(porte.in_tranche(work, 2, 3), [1, 4, 7, 10])

    def test_verdict_needs_a_test_that_ran(self):
        ok = "test result: ok. 1 passed; 0 failed; 0 ignored"
        self.assertTrue(porte.passed(0, ok))
        self.assertTrue(porte.passed(0, "test result: ok. 0 passed; 0 failed; 1 ignored"))
        self.assertFalse(porte.passed(1, ok))
        self.assertFalse(porte.passed(0, "test result: ok. 0 passed; 0 failed; 0 ignored"))
        self.assertFalse(porte.passed(0, ""))

    def test_half_margin(self):
        results = [
            ("a", "vite", 10.0, True, ""),
            ("a", "juste", 150.0, True, ""),
            ("a", "lent", 150.5, True, ""),
            ("a", "rouge", 200.0, False, ""),
        ]
        self.assertEqual([r[1] for r in porte.without_margin(results, 300)], ["lent"])


class Mutants(unittest.TestCase):
    def test_apply_exactly_once(self):
        self.assertEqual(mutants.apply("a < b", "<", "<="), "a <= b")
        self.assertIsNone(mutants.apply("a < b < c", "<", "<="))
        self.assertIsNone(mutants.apply("a > b", "<", "<="))

    def test_list_beside_the_config(self):
        folder = scratch("liste")
        (folder / "porte.toml").write_text(
            '[mutants]\nliste = "m.toml"\nespace_adresse = "1G"\ndelai = 5\n')
        (folder / "m.toml").write_text(
            '[[mutant]]\nbrique = "b"\nfichier = "src/lib.rs"\navant = "x"\napres = "y"\n')
        settings, listed = mutants.load(folder / "porte.toml")
        self.assertEqual(settings["espace_adresse"], 1 << 30)
        self.assertEqual(settings["delai"], 5)
        self.assertEqual(settings["dossiers"], ["crates"])
        self.assertEqual(listed[0]["apres"], "y")

    def test_dependencies_are_fetched_online_mutants_played_offline(self):
        # Un exécuteur neuf n'a aucune crate du registre : le seul appel en
        # ligne les prend, les mutants jouent ensuite hors ligne.
        self.assertEqual(mutants.command(["fetch"], online=True), ["cargo", "fetch", "--locked"])
        self.assertEqual(
            mutants.command(["test", "-q"], online=False),
            ["cargo", "test", "-q", "--locked", "--offline"])
        # Les essais d'un mutant sont ceux de la porte : toutes les
        # fonctionnalités, sinon le code qu'elles gardent n'est pas essayé.
        self.assertEqual(mutants.test_arguments("gres-x"),
                         ["test", "-q", "-p", "gres-x", "--all-features"])

    def test_compiler_message_is_shown_and_cut(self):
        output = "".join(f"ligne {n}\n" for n in range(100))
        shown = mutants.compiler_message(output, lines=5)
        self.assertEqual(shown.splitlines()[:5], [f"    ligne {n}" for n in range(5)])
        self.assertIn("95 lignes de plus", shown)
        self.assertEqual(mutants.compiler_message("", lines=5), "    (aucune sortie)")

    def test_incomplete_mutant_is_refused(self):
        folder = scratch("incomplet")
        (folder / "porte.toml").write_text("")
        (folder / "mutants.toml").write_text('[[mutant]]\nbrique = "b"\navant = "x"\n')
        refused(self, mutants.load, folder / "porte.toml")


if __name__ == "__main__":
    unittest.main(verbosity=1)
