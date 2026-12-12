#!/usr/bin/env python3
"""Reporta las claves que usa la interfaz y las que le faltan a cada idioma.

La clave de un texto es su frase en ingles: `i18n::t("Type a message")`. Un
idioma nuevo es un archivo `crates/whatfast-i18n/locales/<codigo>.json` con su
`meta` y sus `strings`; el `build.rs` lo descubre solo. Este script dice que
claves faltan, para que traducir un idioma sea completar una lista.

Uso:
    python scripts/idiomas.py            # informe
    python scripts/idiomas.py --strict   # falla si falta alguna clave

Nota: las cadenas que llegan a `t` por una variable (las filas del menu de un
mensaje, por ejemplo) no se pueden leer del codigo. El informe cuenta solo las
llamadas literales, que son la mayoria.
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
UI = ROOT / "crates" / "whatfast-ui" / "src"
# Los textos ya no viven solo en la ventana: los crates de la plataforma, la
# captura y los assets tambien llaman al traductor. Se recorren enteros
# (rglob), porque cada uno puede tener submodulos.
FUENTES = [
    UI,
    ROOT / "crates" / "whatfast-media" / "src",
    ROOT / "crates" / "whatfast-platform" / "src",
    ROOT / "crates" / "whatfast-assets" / "src",
]
LOCALES = ROOT / "crates" / "whatfast-i18n" / "locales"

PATTERN = re.compile(r'i18n::t(?:_args)?\(\s*"((?:[^"\\]|\\.)*)"')


def unescape(text: str) -> str:
    """Decodifica los escapes de Rust que pueden aparecer en un texto."""
    out: list[str] = []
    i = 0
    while i < len(text):
        if text[i] != "\\":
            out.append(text[i])
            i += 1
            continue
        if i + 1 >= len(text):
            break
        nxt = text[i + 1]
        if nxt == "u" and text[i + 2] == "{":
            end = text.index("}", i + 3)
            out.append(chr(int(text[i + 3 : end], 16)))
            i = end + 1
        elif nxt == "n":
            out.append("\n")
            i += 2
        else:
            out.append(nxt)
            i += 2
    return "".join(out)


def source_files() -> list[Path]:
    """Todos los .rs de los crates que hablan con el traductor."""
    files: list[Path] = []
    for folder in FUENTES:
        files.extend(sorted(folder.rglob("*.rs")))
    return files


def used_keys() -> set[str]:
    keys: set[str] = set()
    for path in source_files():
        text = path.read_text(encoding="utf-8", errors="surrogateescape")
        for match in PATTERN.finditer(text):
            keys.add(unescape(match.group(1)))
    return keys


def load_locales() -> dict[str, tuple[str, set[str]]]:
    locales: dict[str, tuple[str, set[str]]] = {}
    for path in sorted(LOCALES.glob("*.json")):
        data = json.loads(path.read_text(encoding="utf-8"))
        meta = data.get("meta") or {}
        code = meta.get("code") or path.stem
        name = meta.get("name") or code
        locales[code] = (name, set((data.get("strings") or {}).keys()))
    return locales


#!/usr/bin/env python3
"""Lista los textos de la interfaz que no pasan por el traductor.

El chequeo de siempre (idiomas.py --strict) solo ve las claves que se
escriben literales dentro de i18n::t(...). Este modo mira lo contrario: las
frases que estan en el codigo y no estan ni en un comentario ni dentro de una
llamada al traductor, y que tampoco son la clave de ningun idioma, asi que
nunca se traducen.

Uso:
    python scripts/idiomas.py --audit           # informe
    python scripts/idiomas.py --audit --strict  # falla si queda alguna

Las frases que no son texto de la ventana (rutas, nombres de familia de
fuentes, plataformas) estan en NO_ES_TEXTO con el motivo.
"""

NO_ES_TEXTO = {
    # Nombres propios y tecnicos que se escriben igual en los tres idiomas.
    "Noto Color Emoji",
    "Whatfast emoji refresh",
    "Whatfast tray",
    "Start Menu",
    "Linux (Wayland)",
    "Linux (X11)",
    "VP8 ",
    "Software\\Microsoft\\Windows NT\\CurrentVersion\\Fonts",
    # Datos que se comparan con lo que manda el telefono, no texto de la ventana.
    "Message deleted",
    "Recently used",
    "Frequently used",
    "From your chats",
    # El registro del arranque, que no se ve en la ventana.
    "Whatfast could not open its window.",
    # Aviso CLI por stderr cuando se compila sin el feature `mcp`, no texto de la ventana.
    "This build of Whatfast has no MCP server: compile it with the `mcp` feature.",
    # La descripcion del esquema en el registro de Windows: la muestra el
    # sistema en sus propios dialogos, no la ventana de la aplicacion.
    "URL:WhatsApp protocol",
    "Los mensajes de WhatsApp en una ventana nativa.",
    # Las teclas de los atajos: se escriben igual en los tres idiomas.
    "F6 / Shift+F6",
    "Tab / Shift+Tab",
    "Alt+Up / Alt+Down",
    "Enter / Shift+F10",
    "Ctrl+C / Delete",
    "Ctrl+F /",
    "Ctrl+Shift+S / N / A / H",
    "Ctrl++ / Ctrl+- / Ctrl+0",
    "Ctrl+/ / F1",
}


def _skip_string(text: str, start: int) -> int:
    """Devuelve el indice que sigue a la cadena que abre en start."""
    i = start + 1
    while i < len(text):
        if text[i] == "\\\\":
            i += 2
            continue
        if text[i] == '"':
            return i + 1
        i += 1
    return len(text)


def _skip_parens(text: str, open_paren: int) -> int:
    """Devuelve el indice que sigue al parentesis que cierra la llamada."""
    depth = 0
    i = open_paren
    while i < len(text):
        char = text[i]
        if char == '"':
            i = _skip_string(text, i)
            continue
        if char == "(":
            depth += 1
        elif char == ")":
            depth -= 1
            if depth == 0:
                return i + 1
        i += 1
    return len(text)


def _masked(text: str) -> list[bool]:
    """True en cada caracter que no hay que revisar: comentarios y llamadas."""
    mask = [False] * len(text)
    i = 0
    while i < len(text):
        if text.startswith("//", i):
            end = text.find("\n", i)
            if end < 0:
                end = len(text)
            for k in range(i, end):
                mask[k] = True
            i = end
            continue
        if text.startswith("/*", i):
            end = text.find("*/", i + 2)
            end = len(text) if end < 0 else end + 2
            for k in range(i, end):
                mask[k] = True
            i = end
            continue
        if text[i] == '"':
            i = _skip_string(text, i)
            continue
        if text.startswith("i18n::t", i) or text.startswith("t_args!(", i):
            open_paren = text.find("(", i)
            if open_paren < 0:
                i += 1
                continue
            end = _skip_parens(text, open_paren)
            for k in range(i, end):
                mask[k] = True
            i = end
            continue
        i += 1
    return mask


def _looks_like_prose(value: str) -> bool:
    """Si la cadena parece una frase de la ventana y no un identificador."""
    if len(value) < 4 or " " not in value:
        return False
    if not value[0].isupper():
        return False
    if any(char in value for char in "{}|<>=\\\\;"):
        return False
    if not any(char.isalpha() for char in value):
        return False
    # El dibujo de un icono empieza con la orden de mover y no tiene palabras.
    if value[0] == "M" and value[1:2].isdigit():
        return False
    # Una frase lleva alguna palabra en minuscula; los nombres propios y las
    # combinaciones de teclas no ("F6 / Shift+F6", "PageUp / PageDown").
    if not any(word[:1].islower() for word in value.split() if word):
        return False
    return True


def audit() -> list[str]:
    """Las frases que no se traducen nunca, con su archivo y su linea."""
    keys: set[str] = set()
    for path in sorted(LOCALES.glob("*.json")):
        data = json.loads(path.read_text(encoding="utf-8"))
        keys.update((data.get("strings") or {}).keys())
    report: list[str] = []
    for path in source_files():
        text = path.read_text(encoding="utf-8", errors="surrogateescape")
        mask = _masked(text)
        index = 0
        while index < len(text):
            if text[index] != '"':
                index += 1
                continue
            end = _skip_string(text, index)
            value = unescape(text[index + 1 : end - 1])
            if not mask[index] and _looks_like_prose(value):
                if value not in keys and value not in NO_ES_TEXTO:
                    line = text.count("\n", 0, index) + 1
                    report.append(f"{path.name}:{line}: {value}")
            index = end
    return report


def main() -> int:
    # The console of Windows is not UTF-8: the names of the languages would
    # crash the report.
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    if "--audit" in sys.argv:
        findings = audit()
        print(f"{len(findings)} textos de la interfaz sin traducir")
        for finding in findings:
            print(f"    {finding}")
        if findings and "--strict" in sys.argv:
            return 1
        return 0
    keys = used_keys()
    locales = load_locales()
    print(f"{len(keys)} claves en la interfaz, {len(locales)} idiomas")
    missing_any = False
    for code, (name, strings) in sorted(locales.items()):
        missing = sorted(keys - strings)
        covered = len(keys & strings)
        percentage = covered * 100 // max(len(keys), 1)
        print(f"{code:3} {name:12} {len(strings):4} textos, {percentage:3}% de la interfaz")
        if missing:
            missing_any = True
            for key in missing:
                print(f"    falta: {key}")
    if "--strict" in sys.argv and missing_any:
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
