#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Draws Sash's own wallpapers, a folded sash of cloth in Sash's colours, 3840 x 2160:

    tools/wallpapers.py [FOLDER]        (data/backgrounds)

default-light.jpg and default-dark.jpg (data/backgrounds/README.md says where each shows).
Needs numpy and cjpeg (libjpeg-turbo). The noise that keeps the gradients without
steps has a fixed seed, so the same numpy and cjpeg draw the same files."""
import subprocess
import sys
from pathlib import Path

import numpy as np

W, H = 3840, 2160
TURN = 6.283
yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
x, y = xx / W, yy / H

# How the bands of cloth lie, the farthest first: the middle's height, how far it waves,
# how often, where the wave starts, and the band's width (parts of the picture's height).
FOLDS = [(.30, .09, .75, .4, .20), (.42, .10, .70, 1.0, .19), (.56, .09, .80, 1.7, .16),
         (.66, .08, .72, 2.5, .20)]
# The background's two colours and its lights (x, y, reach, colour, strength), each band's
# two colours, how dark the shadows are and how bright the upper edges.
LIGHT = dict(ground=("#EEF3F5", "#D5EBEA"),
             lights=[(.85, .1, .35, "#FFFFFF", .7), (.1, .95, .35, "#C3D5F3", .7)],
             bands=[("#BFE6E2", "#EAF7F5"), ("#5EC4BE", "#CFF0EC"), ("#A9C6F2", "#E3ECFB"),
                    ("#7FD0CA", "#E4F6F3")],
             shadow=.09, edge=.8)
DARK = dict(ground=("#15191C", "#12282B"),
            lights=[(.82, .12, .34, "#1D4F55", .75), (.12, .95, .30, "#1C2F55", .6)],
            bands=[("#0F2F33", "#1F6A6B"), ("#12414A", "#5EC4BE"), ("#1B2A55", "#4C7FD0"),
                   ("#0E2B2E", "#2E8C88")],
            shadow=.30, edge=.35)


def colour(text):
    return np.array([int(text[i:i + 2], 16) for i in (1, 3, 5)], float) / 255


def mix(a, b, t):
    return a + (b - a) * t[..., None]


def draw(ground, lights, bands, shadow, edge):
    t = np.clip((x * 0.45 + y * 0.75) / 1.2, 0, 1)
    img = mix(colour(ground[0]), colour(ground[1]), t * t * (3 - 2 * t))
    for cx, cy, reach, tint, strength in lights:
        away = ((x - cx) * W / H) ** 2 + (y - cy) ** 2
        img = mix(img, colour(tint), strength * np.exp(-away / (2 * reach * reach)))
    for (middle, wave, often, start, width), (a, b) in zip(FOLDS, bands):
        phase = often * x * TURN
        top = middle + wave * np.sin(phase + start)
        top = top + 0.35 * wave * np.sin(often * 1.9 * x * TURN + start * 1.7)
        deep = width * (0.72 + 0.42 * np.sin(often * 0.8 * x * TURN + start * 2.1))
        deep = np.maximum(np.abs(deep), 0.02)
        across = (y - top) / deep  # 0 at the upper edge, 1 at the lower
        inside = np.clip((y - top) * H, 0, 1) * np.clip((top + deep - y) * H, 0, 1)
        # Its shadow on what lies behind.
        under = np.exp(-np.maximum(y - top - deep, 0) / 0.07) * (y > top + deep)
        img = img * (1 - shadow * under[..., None])
        fold = 0.5 + 0.5 * np.sin(across * 5.2 + 3.1 * np.sin(phase + start) + start)
        cloth = mix(colour(a), colour(b), np.clip(0.15 + 0.85 * (0.6 * fold + 0.4 * x), 0, 1))
        cloth = mix(cloth, np.ones(3), np.exp(-np.maximum(across, 0) * deep / 0.0022) * edge)
        img = mix(img, cloth, inside)
    return img


def save(img, path):
    noise = np.random.default_rng(7).random((H, W, 1)) - 0.5
    pixels = (np.clip(img * 255 + noise, 0, 255) + 0.5).astype(np.uint8)
    subprocess.run(["cjpeg", "-quality", "93", "-sample", "1x1", "-optimize", "-outfile", path],
                   input=b"P6 %d %d 255\n" % (W, H) + pixels.tobytes(), check=True)


folder = Path(sys.argv[1] if len(sys.argv) > 1 else Path(__file__).parent.parent / "data/backgrounds")
save(draw(**LIGHT), folder / "default-light.jpg")
save(draw(**DARK), folder / "default-dark.jpg")
