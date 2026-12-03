"""生成托盘图标 assets/tray.ico（纯 Python，无第三方依赖）。

图标为蓝底白色盾牌+钥匙孔，导出多尺寸 ICO，适配 Windows 托盘 16/20/24/32/48 像素。
"""

import os
import struct
import zlib

SIZES = [16, 20, 24, 32, 48, 64]

BG_TOP = (37, 99, 235)      # 深蓝
BG_BOTTOM = (30, 64, 175)   # 更深蓝
SHIELD = (255, 255, 255)
KEY_HOLE = (37, 99, 235)


def lerp(a, b, t):
    return tuple(int(round(a[i] + (b[i] - a[i]) * t)) for i in range(3))


def inside_shield(x, y):
    """归一化坐标 (0..1) 判断是否在盾牌内。"""
    # 盾牌：上方矩形，下方渐收为尖角
    top, bottom = 0.16, 0.86
    if y < top or y > bottom:
        return False
    width_at = 0.34
    # 上半部分保持宽度，下半部分线性收窄
    mid = 0.52
    if y <= mid:
        half = width_at
    else:
        t = (y - mid) / (bottom - mid)
        half = width_at * (1.0 - t ** 1.5)
    return abs(x - 0.5) <= half


def inside_keyhole(x, y):
    """钥匙孔：上方圆 + 下方梯形。"""
    cx, cy, r = 0.5, 0.40, 0.095
    if (x - cx) ** 2 + (y - cy) ** 2 <= r * r:
        return True
    if 0.40 <= y <= 0.62:
        half = 0.030 + (y - 0.40) * 0.09
        return abs(x - cx) <= half
    return False


def render(size):
    buf = bytearray()
    for py in range(size):
        row = bytearray([0])  # PNG filter type 0
        for px in range(size):
            # 2x2 超采样，边缘更平滑
            acc_bg = [0.0, 0.0, 0.0]
            acc = [0, 0, 0, 0]
            for sy in (0.25, 0.75):
                for sx in (0.25, 0.75):
                    x = (px + sx) / size
                    y = (py + sy) / size
                    if inside_keyhole(x, y):
                        color = KEY_HOLE
                        alpha = 255
                    elif inside_shield(x, y):
                        color = SHIELD
                        alpha = 255
                    else:
                        color = lerp(BG_TOP, BG_BOTTOM, y)
                        alpha = 255
                    for i in range(3):
                        acc[i] += color[i]
                    acc[3] += alpha
            r, g, b, a = (int(round(v / 4)) for v in acc)
            row += bytes([r, g, b, a])
        buf += row
    return bytes(buf)


def chunk(tag, data):
    return (
        struct.pack(">I", len(data))
        + tag
        + data
        + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
    )


def png_bytes(size):
    raw = render(size)
    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def build_ico(path):
    images = [(size, png_bytes(size)) for size in SIZES]
    count = len(images)
    header = struct.pack("<HHH", 0, 1, count)
    offset = 6 + 16 * count
    entries = b""
    payload = b""
    for size, data in images:
        dim = 0 if size >= 256 else size
        entries += struct.pack(
            "<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset
        )
        payload += data
        offset += len(data)
    with open(path, "wb") as f:
        f.write(header + entries + payload)
    return count, sum(len(d) for _, d in images)


if __name__ == "__main__":
    here = os.path.dirname(os.path.abspath(__file__))
    assets = os.path.join(here, "..", "assets")
    os.makedirs(assets, exist_ok=True)
    target = os.path.normpath(os.path.join(assets, "tray.ico"))
    count, total = build_ico(target)
    print(f"已生成 {target}（{count} 个尺寸，{total} 字节）")
