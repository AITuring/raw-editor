// SPDX-License-Identifier: GPL-3.0-or-later
// Test-only bridge to the public librtprocess API. Both methods see the same RGGB values.
#include <librtprocess.h>
#include <array>
#include <limits>
#include <vector>

namespace {
constexpr int n = 640;
constexpr unsigned cfa[2][2] = {{0, 1}, {1, 2}};
constexpr float scale = 65536.f; // RCD's internal normalization

struct Plane {
    std::vector<float> data;
    std::array<float*, n> rows;
    Plane() : data(n * n, std::numeric_limits<float>::quiet_NaN()) {
        for (int y = 0; y < n; ++y) rows[y] = data.data() + y * n;
    }
};
}

extern "C" int demosaic(int method, const float* rgb, float* output) try {
    Plane raw, red, green, blue;
    for (int y = 0; y < n; ++y) {
        for (int x = 0; x < n; ++x) {
            const int i = y * n + x;
            raw.data[i] = rgb[3 * i + cfa[y % 2][x % 2]] * scale;
        }
    }

    auto progress = [](double) { return false; };
    auto in = raw.rows.data(), r = red.rows.data(), g = green.rows.data(), b = blue.rows.data();
    const auto rc = method == 0
        ? rcd_demosaic(n, n, in, r, g, b, cfa, progress, 2, false, false)
        : amaze_demosaic(n, n, 0, 0, n, n, in, r, g, b, cfa, progress, 1., 0, scale, scale);
    if (rc != RP_NO_ERROR) return rc;
    for (int i = 0; i < n * n; ++i) {
        output[3 * i] = red.data[i] / scale;
        output[3 * i + 1] = green.data[i] / scale;
        output[3 * i + 2] = blue.data[i] / scale;
    }
    return 0;
} catch (...) {
    return -1; // Never propagate a C++ exception across the Python boundary.
}
