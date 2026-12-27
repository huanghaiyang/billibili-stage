from PIL import Image, ImageDraw, ImageFilter
import math, os, struct, zlib

S = 1024  # supersampled canvas, final 256
W = 256
root = r"D:\sgames\bili-stage"
assets = os.path.join(root, "assets")
pub = os.path.join(root, "web", "public")
os.makedirs(assets, exist_ok=True)
os.makedirs(pub, exist_ok=True)

img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
px = img.load()

# Rounded-square background with diagonal deep-space gradient + radial glow
radius = int(S * 0.23)
def inside_round(x, y):
    r = radius
    if x < r and y < r:
        return (x - r) ** 2 + (y - r) ** 2 <= r * r
    if x > S - r and y < r:
        return (x - (S - r)) ** 2 + (y - r) ** 2 <= r * r
    if x < r and y > S - r:
        return (x - r) ** 2 + (y - (S - r)) ** 2 <= r * r
    if x > S - r and y > S - r:
        return (x - (S - r)) ** 2 + (y - (S - r)) ** 2 <= r * r
    return True

glow1 = (S * 0.24, S * 0.22)  # pink
glow2 = (S * 0.82, S * 0.18)  # cyan
glow3 = (S * 0.5, S * 0.92)   # violet

for y in range(S):
    for x in range(S):
        if not inside_round(x, y):
            continue
        t = (x + y) / (2 * S)
        r = 9 + 18 * t
        g = 10 + 8 * t
        b = 24 + 34 * t
        d1 = math.hypot(x - glow1[0], y - glow1[1]) / S
        d2 = math.hypot(x - glow2[0], y - glow2[1]) / S
        d3 = math.hypot(x - glow3[0], y - glow3[1]) / S
        g1 = max(0.0, 1.0 - d1 * 2.3) ** 2
        g2 = max(0.0, 1.0 - d2 * 2.5) ** 2
        g3 = max(0.0, 1.0 - d3 * 1.9) ** 2
        r += 255 * 0.38 * g1 + 40 * 0.35 * g2 + 120 * 0.30 * g3
        g += 70 * 0.35 * g1 + 170 * 0.28 * g2 + 60 * 0.25 * g3
        b += 150 * 0.38 * g1 + 230 * 0.34 * g2 + 240 * 0.34 * g3
        px[x, y] = (min(255, int(r)), min(255, int(g)), min(255, int(b)), 255)

# subtle vignette border
draw = ImageDraw.Draw(img, "RGBA")
draw.rounded_rectangle([S*0.035, S*0.035, S*0.965, S*0.965], radius=int(S*0.21), outline=(255, 255, 255, 26), width=int(S*0.012))

# glow behind TV
glow = Image.new("RGBA", (S, S), (0, 0, 0, 0))
gd = ImageDraw.Draw(glow)
gd.ellipse([S*0.18, S*0.22, S*0.82, S*0.86], fill=(251, 114, 153, 120))
glow = glow.filter(ImageFilter.GaussianBlur(S*0.09))
img.alpha_composite(glow)
draw = ImageDraw.Draw(img, "RGBA")

# TV body: dark glass with neon gradient stroke
tv = [S*0.21, S*0.31, S*0.79, S*0.82]
draw.rounded_rectangle(tv, radius=int(S*0.105), fill=(13, 14, 32, 238))
# outer gradient-like pink/cyan outline (two strokes)
draw.rounded_rectangle(tv, radius=int(S*0.105), outline=(251, 114, 153, 255), width=int(S*0.026))
draw.rounded_rectangle([S*0.235, S*0.335, S*0.765, S*0.795], radius=int(S*0.082), outline=(34, 211, 238, 210), width=int(S*0.012))

# screen gradient fill
screen = Image.new("RGBA", (S, S), (0, 0, 0, 0))
sd = ImageDraw.Draw(screen)
for y in range(int(S*0.365), int(S*0.765)):
    t = (y - S*0.365) / (S*0.4)
    col = (int(251 - 20*t), int(114 + 40*t), int(153 + 70*t), 255)
    sd.line([(S*0.27, y), (S*0.73, y)], fill=col)
mask = Image.new("L", (S, S), 0)
ImageDraw.Draw(mask).rounded_rectangle([S*0.27, S*0.365, S*0.73, S*0.765], radius=int(S*0.06), fill=255)
img.paste(screen, (0, 0), mask)
# glass highlight
hl = Image.new("RGBA", (S, S), (0, 0, 0, 0))
ImageDraw.Draw(hl).rounded_rectangle([S*0.29, S*0.385, S*0.71, S*0.56], radius=int(S*0.045), fill=(255, 255, 255, 38))
img.alpha_composite(hl)
mask2 = Image.new("L", (S, S), 0)
ImageDraw.Draw(mask2).rounded_rectangle([S*0.27, S*0.365, S*0.73, S*0.765], radius=int(S*0.06), fill=255)
img.putalpha(Image.composite(img.getchannel("A"), Image.new("L", (S, S), 0), Image.eval(mask2, lambda v: 255)) ) if False else None

draw = ImageDraw.Draw(img, "RGBA")
# play triangle on screen (white, rounded-ish)
tri = [(S*0.455, S*0.475), (S*0.455, S*0.665), (S*0.625, S*0.57)]
draw.polygon(tri, fill=(255, 255, 255, 245))

# antennas
draw.line([(S*0.40, S*0.33), (S*0.30, S*0.205)], fill=(255, 255, 255, 245), width=int(S*0.03))
draw.line([(S*0.60, S*0.33), (S*0.72, S*0.22)], fill=(255, 255, 255, 245), width=int(S*0.03))
draw.ellipse([S*0.268, S*0.175, S*0.332, S*0.239], fill=(34, 211, 238, 255))
draw.ellipse([S*0.688, S*0.188, S*0.752, S*0.252], fill=(251, 114, 153, 255))

# tiny star sparkles
for (sx, sy, sr, c) in [(0.14, 0.60, 0.012, (255,255,255,210)), (0.86, 0.52, 0.010, (34,211,238,220)), (0.80, 0.88, 0.008, (255,255,255,190)), (0.16, 0.86, 0.007, (251,114,153,220)), (0.87, 0.75, 0.006, (255,255,255,160))]:
    draw.ellipse([S*(sx-sr), S*(sy-sr), S*(sx+sr), S*(sy+sr)], fill=c)

# clip to rounded square (outer)
clip = Image.new("L", (S, S), 0)
ImageDraw.Draw(clip).rounded_rectangle([0, 0, S-1, S-1], radius=radius, fill=255)
out = Image.new("RGBA", (S, S), (0, 0, 0, 0))
out.paste(img, (0, 0), clip)
final = out.resize((W, W), Image.LANCZOS)
final.save(os.path.join(assets, "icon_256.png"))
final.save(os.path.join(pub, "icon.png"))
open(os.path.join(assets, "icon_256.rgba"), "wb").write(final.tobytes())
# ico with multiple sizes
final.save(os.path.join(assets, "icon.ico"), sizes=[(16,16),(24,24),(32,32),(48,48),(64,64),(128,128),(256,256)])
print("icon written", os.path.getsize(os.path.join(assets, "icon.ico")), "bytes; rgba", os.path.getsize(os.path.join(assets, "icon_256.rgba")))
