"""Generate HDRShot app icon: Bold H with HDR spectral gradient on dark background."""

from PIL import Image, ImageDraw
import struct
import io
import os

SIZES = [1024, 256, 128, 32]
OUT_DIR = os.path.join(os.path.dirname(__file__), "..", "crates", "hdrshot-app", "icons")


def lerp_color(c1: tuple, c2: tuple, t: float) -> tuple:
    """Linear interpolate between two RGB colors."""
    return tuple(int(a + (b - a) * t) for a, b in zip(c1, c2))


def hdr_gradient_color(t: float) -> tuple:
    """Map t in [0,1] (bottom=0, top=1) to HDR spectral gradient color.
    Warm orange at bottom → yellow → project cyan → indigo at top.
    """
    stops = [
        (0.0, (249, 115, 22)),   # orange-500
        (0.30, (234, 179, 8)),   # yellow-500
        (0.60, (34, 211, 238)),  # cyan-400 (project accent)
        (1.0, (99, 102, 241)),   # indigo-500
    ]
    # Find the two stops surrounding t
    for i in range(len(stops) - 1):
        t0, c0 = stops[i]
        t1, c1 = stops[i + 1]
        if t <= t1:
            local_t = (t - t0) / (t1 - t0) if t1 != t0 else 0
            return lerp_color(c0, c1, local_t)
    return stops[-1][1]


def make_h_mask(size: int) -> Image.Image:
    """Create an alpha mask of the H letter shape."""
    mask = Image.new("L", (size, size), 0)
    draw = ImageDraw.Draw(mask)

    # H proportions relative to size
    pad = size * 0.16        # padding from edges
    bar_w = size * 0.165     # vertical bar width
    cross_h = size * 0.165   # horizontal crossbar height

    left = pad
    right = size - pad
    top = pad
    bottom = size - pad
    h_width = right - left
    h_height = bottom - top

    # Left vertical bar
    draw.rectangle([left, top, left + bar_w, bottom], fill=255)
    # Right vertical bar
    draw.rectangle([right - bar_w, top, right, bottom], fill=255)
    # Horizontal crossbar (centered vertically)
    cross_top = top + (h_height - cross_h) / 2
    draw.rectangle([left, cross_top, right, cross_top + cross_h], fill=255)

    return mask


def make_icon(size: int) -> Image.Image:
    """Generate the full icon at given size."""
    # Dark background with rounded rectangle
    bg_color = (9, 9, 11)  # zinc-950
    img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    draw = ImageDraw.Draw(img)

    # Rounded rectangle background
    corner_r = int(size * 0.195)  # ~20% radius like macOS/Windows icons
    draw.rounded_rectangle([0, 0, size - 1, size - 1], radius=corner_r, fill=bg_color)

    # Create gradient image for the H
    gradient = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    pad = size * 0.16
    top = pad
    bottom = size - pad
    h_height = bottom - top

    for y in range(size):
        # t=0 at bottom, t=1 at top
        t = 1.0 - (y - top) / h_height
        t = max(0.0, min(1.0, t))
        color = hdr_gradient_color(t)
        for x in range(size):
            gradient.putpixel((x, y), color + (255,))

    # Apply H mask to gradient
    h_mask = make_h_mask(size)
    gradient.putalpha(h_mask)

    # Composite gradient H onto background
    img = Image.alpha_composite(img, gradient)

    # Add subtle glow: slightly bloomed version of H behind it
    if size >= 128:
        from PIL import ImageFilter
        glow_layer = Image.new("RGBA", (size, size), (0, 0, 0, 0))
        # Use cyan glow color
        glow_color = (34, 211, 238, 40)
        glow_solid = Image.new("RGBA", (size, size), glow_color)
        glow_mask = h_mask.filter(ImageFilter.GaussianBlur(radius=size * 0.025))
        glow_solid.putalpha(glow_mask)
        glow_layer = Image.alpha_composite(glow_layer, glow_solid)
        # Insert glow UNDER the H (composite bg + glow + H)
        base = Image.new("RGBA", (size, size), (0, 0, 0, 0))
        draw2 = ImageDraw.Draw(base)
        draw2.rounded_rectangle([0, 0, size - 1, size - 1], radius=corner_r, fill=bg_color)
        base = Image.alpha_composite(base, glow_layer)
        base = Image.alpha_composite(base, gradient)
        img = base

    return img


def create_ico(images: dict, path: str):
    """Create ICO file from dict of {size: Image}."""
    # Use Pillow's built-in ICO save
    # Need to provide all sizes as a list
    sizes_to_include = [256, 128, 48, 32, 16]
    frames = []
    for s in sizes_to_include:
        if s in images:
            frames.append(images[s])
        else:
            # Resize from largest available
            largest = max(images.keys())
            frames.append(images[largest].resize((s, s), Image.Resampling.LANCZOS))

    # Save as ICO - Pillow handles this
    frames[0].save(
        path,
        format="ICO",
        sizes=[(f.width, f.height) for f in frames],
        append_images=frames[1:],
    )


def main():
    os.makedirs(OUT_DIR, exist_ok=True)

    images = {}
    for size in SIZES:
        print(f"Generating {size}x{size}...")
        img = make_icon(size)
        images[size] = img

        # Save PNG
        if size == 1024:
            img.save(os.path.join(OUT_DIR, "icon.png"))
        else:
            img.save(os.path.join(OUT_DIR, f"{size}x{size}.png"))

    # Generate additional sizes for ICO
    for extra_size in [48, 16]:
        print(f"Generating {extra_size}x{extra_size} (for ICO)...")
        images[extra_size] = make_icon(extra_size)

    # Create ICO
    print("Creating icon.ico...")
    create_ico(images, os.path.join(OUT_DIR, "icon.ico"))

    # Also save 256x256 as icon.png for Tauri (some configs reference it)
    print("Done! Icons saved to", OUT_DIR)


if __name__ == "__main__":
    main()
