"""CIEDE2000 for ColorChecker Lab values and sRGB render comparisons."""

import numpy as np


def lab_d50(rgb):
    """Bradford-adapted sRGB to CIELAB under D50. Input shape (..., 3), range 0–1."""
    rgb = np.asarray(rgb, dtype=np.float64)
    linear = np.where(rgb <= 0.04045, rgb / 12.92, ((rgb + 0.055) / 1.055)**2.4)
    xyz = linear @ np.array([[.4360747, .3850649, .1430804],
                             [.2225045, .7168786, .0606169],
                             [.0139322, .0971045, .7141733]]).T
    xyz /= [.96422, 1., .82521]
    d = 6/29
    x, y, z = np.moveaxis(np.where(xyz > d**3, np.cbrt(xyz), xyz/(3*d*d)+4/29), -1, 0)
    return np.stack([116*y-16, 500*(x-y), 200*(y-z)], axis=-1)


def ciede2000(left, right):
    """Vectorized CIEDE2000 with kL = kC = kH = 1 and angles in degrees.

    Matches the color-difference convention of stack_pipeline/tone/color_metrics.rs.
    Implementation notes and validation data by Sharma, Wu and Dalal (2005):
    https://hajim.rochester.edu/ece/sites/gsharma/ciede2000/
    """
    def unpack(lab):
        a = np.asarray(lab, dtype=np.float64)
        if a.shape[-1:] != (3,) or not np.isfinite(a).all():
            raise ValueError('Expected finite Lab triples')
        return np.moveaxis(a, -1, 0)

    def chroma_factor(c):
        power = c**7
        return np.sqrt(power / (power + 25**7))

    l1, a1, b1 = unpack(left)
    l2, a2, b2 = unpack(right)
    g = .5 * (1 - chroma_factor((np.hypot(a1, b1) + np.hypot(a2, b2)) / 2))
    a1p, a2p = (1 + g) * a1, (1 + g) * a2
    c1, c2 = np.hypot(a1p, b1), np.hypot(a2p, b2)
    h1 = np.where(c1 == 0, 0, np.degrees(np.arctan2(b1, a1p)) % 360)
    h2 = np.where(c2 == 0, 0, np.degrees(np.arctan2(b2, a2p)) % 360)
    # The short arc changes discontinuously at 180 degrees. Keep exact
    # antipodes on the specified <= 180 branch despite atan2 roundoff.
    achromatic = (c1 == 0) | (c2 == 0)
    wrap = np.abs(h2 - h1) > 180 + 1e-12
    dh = np.where(achromatic, 0, h2 - h1 - np.where(wrap, np.sign(h2 - h1) * 360, 0))
    mean_h = np.where(achromatic, h1 + h2, ((h1 + h2) / 2 + np.where(wrap, 180, 0)) % 360)
    mean_c = (c1 + c2) / 2
    l_squared = ((l1 + l2) / 2 - 50)**2
    t = (1 - .17*np.cos(np.radians(mean_h - 30)) + .24*np.cos(np.radians(2*mean_h))
         + .32*np.cos(np.radians(3*mean_h + 6)) - .20*np.cos(np.radians(4*mean_h - 63)))
    rt = -2 * chroma_factor(mean_c) * np.sin(np.radians(60*np.exp(-((mean_h - 275)/25)**2)))
    dl = (l2 - l1) / (1 + .015*l_squared/np.sqrt(20 + l_squared))
    dc = (c2 - c1) / (1 + .045*mean_c)
    d_h = 2*np.sqrt(c1*c2)*np.sin(np.radians(dh/2)) / (1 + .015*mean_c*t)
    return np.sqrt(np.maximum(0, dl**2 + dc**2 + d_h**2 + rt*dc*d_h))
