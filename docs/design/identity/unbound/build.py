"""Generate the Unbound mark, app icon, PNG sizes and .ico from the geometry below.

Run from anywhere:  python -I build.py
Needs Pillow and Microsoft Edge (rasterises the SVG headless, transparent background).
Every output in this folder except README.md and check.html is written by this script.
"""
import os, shutil, subprocess, sys, tempfile, time
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"

ACCENT = "#4c8dff"   # editor accent (dark theme), docs/design/editor-mockups/A-final/base.css
INK_DARK = "#16181c"  # editor bg1, used for the one-colour dark form
TILE = "#1a1d22"      # editor bg2: the app-icon tile (the user chose dark over the accent)
TILE_EDGE = "#3a3f49" # hairline so the tile still has an edge on a dark taskbar
INK_LIGHT = "#ffffff"

# The mark, on a 48-unit grid. A closed link and, beside it, an open link knocked
# off its axis by 14 degrees: the chain is broken. The open link was drawn as
# "M31.5 15.5H37a7 7 0 0 1 0 14h-5.5" rotated -14 deg about (37,22), then moved
# down 1 unit to centre the ink; the points below are that result, rounded.
def mark(stroke=4.0, color="currentColor", gap=0.0):
    """gap > 0 pulls the closed link left and pushes the open one right (small sizes)."""
    s = f'fill="none" stroke="{color}" stroke-width="{stroke:g}"'
    return (f'<rect x="{4 - gap:g}" y="18" width="24" height="14" rx="7" {s}/>'
            f'<g transform="translate({gap:g} 0)"><path d="M30.09 18.02L35.43 16.69A7 7 0 0 1 38.81 30.28L33.48 31.61" {s} '
            f'stroke-linecap="round" stroke-linejoin="round"/></g>')

def svg_mark(color="currentColor"):
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48" width="48" height="48">{mark(color=color)}</svg>\n'

# App icon: dark rounded square with a hairline edge, white mark. Corner radius 22% of the side.
# Large form: mark box = 60% of the side. Small form (<= 24 px): 78% and a heavier
# stroke so the links keep a full pixel of ink.
def svg_icon(small=False):
    box, stroke, gap = (0.80, 4.4, 1.5) if small else (0.60, 4.0, 0.0)
    m = 1024 * box
    off = (1024 - m) / 2
    return ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">'
            f'<rect x="4" y="4" width="1016" height="1016" rx="221" fill="{TILE}" stroke="{TILE_EDGE}" stroke-width="8"/>'
            f'<svg x="{off:g}" y="{off:g}" width="{m:g}" height="{m:g}" viewBox="0 0 48 48">{mark(stroke, INK_LIGHT, gap)}</svg>'
            '</svg>\n')

def write(name, text):
    with open(os.path.join(HERE, name), "w", encoding="utf-8", newline="\n") as f:
        f.write(text)

def raster(svg_text, out_png, size=1024):
    tmp = tempfile.mkdtemp(prefix="unbound-")
    try:
        page = os.path.join(tmp, "p.html")
        with open(page, "w", encoding="utf-8") as f:
            f.write(f'<!DOCTYPE html><html><body style="margin:0;background:transparent">'
                    f'<div style="width:{size}px;height:{size}px">{svg_text.replace("<svg ", f"<svg style=\"display:block;width:{size}px;height:{size}px\" ", 1)}</div></body></html>')
        if os.path.exists(out_png):
            os.remove(out_png)
        # Edge headless sometimes stays alive after writing the screenshot: wait for
        # the file to appear, then end the process tree ourselves.
        proc = subprocess.Popen([EDGE, "--headless", "--disable-gpu", "--hide-scrollbars",
                        "--force-device-scale-factor=1", "--default-background-color=00000000",
                        f"--user-data-dir={os.path.join(tmp, 'ud')}", f"--window-size={size},{size}",
                        f"--screenshot={out_png}", "file:///" + page.replace("\\", "/")],
                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            for _ in range(600):
                if proc.poll() is not None or (os.path.exists(out_png) and os.path.getsize(out_png) > 0):
                    break
                time.sleep(0.1)
            time.sleep(0.5)
        finally:
            if proc.poll() is None:
                subprocess.run(["taskkill", "/PID", str(proc.pid), "/T", "/F"], capture_output=True)
            proc.wait(timeout=30)
        if not os.path.exists(out_png):
            sys.exit(f"Edge did not write {out_png}")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    im = Image.open(out_png).convert("RGBA")
    if im.size != (size, size):
        sys.exit(f"{out_png}: got {im.size}, wanted {size}")
    return im

def main():
    write("mark.svg", svg_mark())
    write("mark-dark.svg", svg_mark(INK_DARK))
    write("mark-white.svg", svg_mark(INK_LIGHT))
    write("mark-accent.svg", svg_mark(ACCENT))
    write("app-icon.svg", svg_icon())
    write("app-icon-small.svg", svg_icon(small=True))

    png = os.path.join(HERE, "png"); os.makedirs(png, exist_ok=True)
    big = raster(svg_icon(), os.path.join(png, "unbound-1024.png"))
    small = raster(svg_icon(small=True), os.path.join(png, "_small-1024.png"))
    os.remove(os.path.join(png, "_small-1024.png"))
    sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256, 512]
    frames = {}
    for n in sizes:
        src = small if n <= 24 else big
        frames[n] = src.resize((n, n), Image.BOX)  # area average = exact coverage AA
        frames[n].save(os.path.join(png, f"unbound-{n}.png"))
    ico = [16, 20, 24, 32, 40, 48, 64, 256]
    # Pillow writes each requested size from the base image; give it per-size frames.
    frames[256].save(os.path.join(HERE, "unbound.ico"), format="ICO",
                     sizes=[(n, n) for n in ico], append_images=[frames[n] for n in ico if n != 256])
    print("ok:", ", ".join(f"{n}px" for n in sizes + [1024]), "+ unbound.ico", ico)

if __name__ == "__main__":
    main()
