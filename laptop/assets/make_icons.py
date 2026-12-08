"""Renders icon.svg (and icon-small.svg for <=24 px) at every Windows icon size with Edge, and packs
them into icon.ico, plus icon.png (256 px). Each size is drawn at that size, not scaled from 256,
so small icons stay sharp. Run: python assets/make_icons.py (from laptop/)."""
import os, subprocess, sys, tempfile
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
SIZES = [256, 128, 96, 64, 48, 40, 32, 24, 20, 16]
EDGE = next(p for p in (os.path.expandvars(r"%ProgramFiles(x86)%\Microsoft\Edge\Application\msedge.exe"),
                        os.path.expandvars(r"%ProgramFiles%\Microsoft\Edge\Application\msedge.exe")) if os.path.isfile(p))

def main():
    big = open(os.path.join(HERE, "icon.svg"), encoding="utf-8").read()
    small = open(os.path.join(HERE, "icon-small.svg"), encoding="utf-8").read()
    x, imgs, places = 0, [], []
    for s in SIZES:
        svg = (small if s <= 24 else big).replace("<svg ", f'<svg width="{s}" height="{s}" ', 1)
        imgs.append(f'<div style="position:absolute;left:{x}px;top:0">{svg}</div>')
        places.append((x, s))
        x += s + 8
    html = "<html><body style='margin:0;background:transparent'>" + "".join(imgs) + "</body></html>"
    with tempfile.TemporaryDirectory() as d:
        page, shot = os.path.join(d, "i.html"), os.path.join(d, "i.png")
        open(page, "w", encoding="utf-8").write(html)
        subprocess.run([EDGE, "--headless", "--disable-gpu", "--force-device-scale-factor=1", "--hide-scrollbars",
                        "--default-background-color=00000000", f"--window-size={x},{SIZES[0] + 8}",
                        f"--user-data-dir={os.path.join(d, 'u')}", f"--screenshot={shot}", "file:///" + page.replace("\\", "/")],
                       check=True, capture_output=True, timeout=60)
        sheet = Image.open(shot).convert("RGBA")
        icons = [sheet.crop((px, 0, px + s, s)) for px, s in places]
    assert all(i.getpixel((i.width // 2, i.height // 2))[3] == 255 for i in icons), "render came out empty"
    icons[0].save(os.path.join(HERE, "icon.png"))
    icons[0].save(os.path.join(HERE, "icon.ico"), format="ICO", sizes=[(s, s) for s in SIZES], append_images=icons[1:])
    print("wrote icon.ico", [i.size for i in icons])

if __name__ == "__main__":
    sys.exit(main())
