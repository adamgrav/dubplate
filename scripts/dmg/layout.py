"""Build the Finder window, then check the layout on the mounted image."""
import sys
from pathlib import Path

from dmgbuild import build_dmg
from ds_store import DSStore

icons = {
    "Dubplate.app": (184, 195),
    "Applications": (476, 195),
    # Keep support files below the artwork when Finder shows hidden files.
    ".background.tiff": (184, 610),
    ".VolumeIcon.icns": (476, 610),
}
action, source, destination = sys.argv[1:]
if action == "build":
    build_dmg(destination, "Dubplate", settings={
        "files": [source],
        "symlinks": {"Applications": "/Applications"},
        "background": str(Path(destination).parent / "sleeve.tiff"),
        "icon": str(Path(source) / "Contents/Resources/App.icns"),
        "window_rect": ((160, 160), (660, 454)),
        "icon_locations": icons,
        "text_size": 13,
        "icon_size": 112,
        "default_view": "icon-view",
    })
elif action == "verify":
    root = Path(destination)
    assert (root / "Applications").readlink() == Path("/Applications")
    assert (root / ".background.tiff").read_bytes() == Path(source).read_bytes()
    with DSStore.open(str(root / ".DS_Store"), "r") as store:
        window = store["."]["bwsp"]
        assert window["WindowBounds"].endswith("{660, 454}}")
        assert not window["ShowToolbar"] and not window["ShowSidebar"]
        view = store["."]["icvp"]
        assert view["backgroundImageAlias"] and view["backgroundType"] == 2
        assert view["iconSize"] == 112 and view["textSize"] == 13
        for name, position in icons.items():
            assert store[name]["Iloc"] == position
else:
    raise ValueError(action)
