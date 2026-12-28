"""Regenerate the desktop icon font with FontTools after adding Material icons."""
from pathlib import Path
import re

from fontTools import subset
from fontTools.ttLib import TTFont

desktop = Path(__file__).resolve().parents[1] / "desktop"
fonts = desktop / "assets/fonts"
source = "\n".join(p.read_text(encoding="utf-8") for p in (desktop / "src").rglob("*.rs"))
icons = {ord(c) for c in source if "\ue000" <= c <= "\uf8ff"}
icons.update(int(code, 16) for code in re.findall(r"\\u\{([eEfF][a-fA-F0-9]{3})\}", source)
             if int(code, 16) <= 0xf8ff)
font = TTFont(fonts / "MaterialIcons-Regular.ttf", recalcTimestamp=False)
assert icons and icons <= font.getBestCmap().keys()
subsetter = subset.Subsetter()
# GPUI on macOS rejects fonts without the 'm' glyph used for text measurement.
subsetter.populate(unicodes=icons, text="m")
subsetter.subset(font)
output = fonts / "RechoIcons.ttf"
font.save(output)
assert set(TTFont(output).getBestCmap()) == icons | {ord("m")}
