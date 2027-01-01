using System.Collections.Generic;
using System.Linq;
using Liascape.Models;

namespace Liascape.Helpers;

public static class ThemeService
{
    // Warn is written in small words and glyphs on every ground a theme has: at least 4.5:1 on bgBase, bgMantle, bgCrust and
    // surface0, and on bgCrust at 90 % over a black picture (the "Download incomplete" card). So the light themes carry an
    // amber that dark, turned towards orange (a plain dark amber is brown and says nothing; Gruvbox Light's keeps its hue, its
    // accent is that orange), never the palette's value. Guard: app/shell/warn-contrast.js, called by the
    // probes that show a warning (--probe probe-health.js "missing: the warnings read").
    // The light themes' Danger and Success are written in words too, so they are as dark (also on DangerBg and on their own 14 %
    // tint), and hold apart from Warn: the red turned towards crimson, an olive green towards green. Text on a fill of either is
    // black or white by the fill's lightness (index.css .btn.danger.solid, .badge.inlib). Guard: the cells calling warnReads
    // with lightOnly, and both fills in every theme
    public static readonly IReadOnlyList<AppTheme> All = new List<AppTheme>
    {
        // ── Catppuccin ──────────────────────────────────────────────────────────
        new("Catppuccin Mocha",
            "#1e1e2e", "#181825", "#11111b",
            "#313244", "#45475a", "#585b70",
            "#cdd6f4", "#a6adc8", "#6c7086",
            "#89b4fa", "#1e1e2e", "#a8c7ff",
            "#f38ba8", "#3d1f24", "#a6e3a1", "#f9e2af"),

        new("Catppuccin Macchiato",
            "#24273a", "#1e2030", "#181926",
            "#363a4f", "#494d64", "#5b6078",
            "#cad3f5", "#a5adcb", "#6e738d",
            "#8aadf4", "#24273a", "#a5c9f7",
            "#ed8796", "#3a1f24", "#a6da95", "#eed49f"),

        new("Catppuccin Frappé",
            "#303446", "#292c3c", "#232634",
            "#414559", "#51576d", "#626880",
            "#c6d0f5", "#a5adce", "#737994",
            "#8caaee", "#303446", "#a8c0f0",
            "#e78284", "#3a1f24", "#a6d189", "#e5c890"),

        new("Catppuccin Latte",
            "#eff1f5", "#e6e9ef", "#dce0e8",
            "#ccd0da", "#bcc0cc", "#acb0be",
            "#4c4f69", "#6c6f85", "#9ca0b0",
            "#1e66f5", "#eff1f5", "#3d7ff5",
            "#a7003b", "#f5d0d3", "#186301", "#8b3c00"),

        // ── Dracula ─────────────────────────────────────────────────────────────
        new("Dracula",
            "#282a36", "#21222c", "#191a21",
            "#373844", "#44475a", "#525663",
            "#f8f8f2", "#c8c8c8", "#6272a4",
            "#bd93f9", "#282a36", "#caa3fb",
            "#ff5555", "#3d1a1a", "#50fa7b", "#f1fa8c"),

        // ── Nord ────────────────────────────────────────────────────────────────
        new("Nord",
            "#2e3440", "#262b35", "#1d2128",
            "#3b4252", "#434c5e", "#4c566a",
            "#eceff4", "#d8dee9", "#81a1c1",
            "#88c0d0", "#2e3440", "#9fcbd6",
            "#bf616a", "#3a2020", "#a3be8c", "#ebcb8b"),

        // ── Tokyo Night ─────────────────────────────────────────────────────────
        new("Tokyo Night",
            "#1a1b26", "#16161e", "#13131a",
            "#1f2335", "#292e42", "#3b4261",
            "#c0caf5", "#9aa5ce", "#565f89",
            "#7aa2f7", "#1a1b26", "#8db0f8",
            "#f7768e", "#3d1f25", "#9ece6a", "#e0af68"),

        new("Tokyo Storm",
            "#24283b", "#1f2335", "#1a1b26",
            "#2a2e42", "#343b51", "#444b6a",
            "#c0caf5", "#9aa5ce", "#565f89",
            "#7aa2f7", "#24283b", "#8db0f8",
            "#f7768e", "#3d1f25", "#9ece6a", "#e0af68"),

        new("Tokyo Day",
            "#e1e2e7", "#d5d6db", "#c8cad2",
            "#c4c8da", "#b4b5c4", "#a1a2b8",
            "#343b58", "#565a6e", "#9699a3",
            "#2e7de9", "#e1e2e7", "#4d8fe9",
            "#8d0231", "#f0d0d0", "#2a5200", "#763300"),

        // ── Gruvbox ─────────────────────────────────────────────────────────────
        new("Gruvbox Dark",
            "#282828", "#1d2021", "#181818",
            "#3c3836", "#504945", "#665c54",
            "#ebdbb2", "#d5c4a1", "#928374",
            "#fe8019", "#282828", "#ff9a40",
            "#fb4934", "#3d1a18", "#b8bb26", "#fabd2f"),

        new("Gruvbox Light",
            "#fbf1c7", "#f2e5bc", "#ebdbb2",
            "#d5c4a1", "#bdae93", "#a89984",
            "#3c3836", "#504945", "#7c6f64",
            "#af3a03", "#fbf1c7", "#c94505",
            "#a3022d", "#f9d0ce", "#325c12", "#70490c"),

        // ── One Dark ────────────────────────────────────────────────────────────
        new("One Dark",
            "#282c34", "#21252b", "#1b1f27",
            "#2c313c", "#3e4452", "#545862",
            "#abb2bf", "#9199a6", "#5c6370",
            "#61afef", "#282c34", "#7ec0f2",
            "#e06c75", "#3d1e22", "#98c379", "#e5c07b"),

        // ── Solarized ───────────────────────────────────────────────────────────
        new("Solarized Dark",
            "#002b36", "#00222d", "#001a22",
            "#073642", "#0d4452", "#1a5566",
            "#839496", "#657b83", "#586e75",
            "#268bd2", "#002b36", "#3d9fe0",
            "#dc322f", "#2d1515", "#859900", "#c29300"),

        new("Solarized Light",
            "#fdf6e3", "#eee8d5", "#e0d9c4",
            "#eee8d5", "#d7cfba", "#c0b8a3",
            "#657b83", "#839496", "#93a1a1",
            "#268bd2", "#fdf6e3", "#3d9fe0",
            "#9f0137", "#f5cece", "#235e01", "#853900"),

        // ── Rosé Pine ───────────────────────────────────────────────────────────
        new("Rosé Pine",
            "#191724", "#1f1d2e", "#26233a",
            "#403d52", "#524f67", "#6e6a86",
            "#e0def4", "#908caa", "#6e6a86",
            "#c4a7e7", "#191724", "#d0b9ef",
            "#eb6f92", "#3d1e28", "#31748f", "#f6c177"),

        new("Rosé Pine Moon",
            "#232136", "#2a273f", "#393552",
            "#393552", "#44415a", "#56526e",
            "#e0def4", "#908caa", "#6e6a86",
            "#c4a7e7", "#232136", "#d0b9ef",
            "#eb6f92", "#3d1e28", "#3e8fb0", "#f6c177"),

        new("Rosé Pine Dawn",
            "#faf4ed", "#f2e9e1", "#ede8df",
            "#dfdad9", "#ccc9c4", "#b4b0ae",
            "#575279", "#6f6e7d", "#9893a5",
            "#907aa9", "#faf4ed", "#a090c0",
            "#a03056", "#f7dde5", "#20627c", "#944000"),

        // ── Everforest ──────────────────────────────────────────────────────────
        new("Everforest Dark",
            "#2d353b", "#272e33", "#1e2326",
            "#374145", "#414b50", "#495156",
            "#d3c6aa", "#c9b89a", "#7a8478",
            "#a7c080", "#2d353b", "#b8cd96",
            "#e67e80", "#4e3b3f", "#a7c080", "#dbbc7f"),

        new("Everforest Light",
            "#fdf6e3", "#f8f0d7", "#f2e9cb",
            "#e0d8be", "#d0c9ac", "#c0ba9a",
            "#5c6a72", "#708089", "#939f91",
            "#8da101", "#fdf6e3", "#a0b503",
            "#b1003e", "#f9d3d0", "#1d6902", "#944000"),

        // ── Kanagawa ────────────────────────────────────────────────────────────
        new("Kanagawa Wave",
            "#1f1f28", "#16161d", "#13131a",
            "#2a2a37", "#363646", "#54546d",
            "#dcd7ba", "#c8c093", "#727169",
            "#7e9cd8", "#1f1f28", "#96b2e0",
            "#c34043", "#3d1a1a", "#76946a", "#e6c384"),

        new("Kanagawa Dragon",
            "#181616", "#0d0c0c", "#0a0908",
            "#282727", "#393836", "#625e5a",
            "#c5c9c5", "#a6a69c", "#717c7c",
            "#7e9cd8", "#181616", "#96b2e0",
            "#c34043", "#3d1a1a", "#87a987", "#c4b28a"),

        new("Kanagawa Lotus",
            "#f2ecbc", "#e7dba0", "#dfd3a0",
            "#d7d1b3", "#c4c09a", "#b0ab83",
            "#545464", "#7a7a8e", "#9ea4a2",
            "#4d699b", "#f2ecbc", "#6082b0",
            "#97043b", "#f5d0d4", "#305702", "#7e3700"),

        // ── Ayu ─────────────────────────────────────────────────────────────────
        new("Ayu Dark",
            "#0f1419", "#0d1117", "#0a0e14",
            "#16191e", "#1c1e24", "#232630",
            "#e6e1cf", "#c7c0ad", "#5c6773",
            "#ff9940", "#0f1419", "#ffad66",
            "#ff3333", "#3d1515", "#b8cc52", "#e6b450"),

        new("Ayu Mirage",
            "#1f2430", "#191e2b", "#141924",
            "#242b3b", "#2b3347", "#343d50",
            "#cccac2", "#b8b5ae", "#5c6773",
            "#f29718", "#1f2430", "#f5ad45",
            "#ff3333", "#3d1515", "#bae67e", "#ffcc66"),

        new("Ayu Light",
            "#f8f9fa", "#edf0f2", "#e1e5e8",
            "#d1d5da", "#bcc2c8", "#a8afb5",
            "#5c6773", "#6c7480", "#959da6",
            "#f29718", "#f8f9fa", "#f5ad45",
            "#ac023d", "#ffd5d5", "#386401", "#903e00"),

        // ── Poimandres ──────────────────────────────────────────────────────────
        new("Poimandres",
            "#1b1e28", "#171922", "#13141d",
            "#252837", "#303445", "#3d4255",
            "#e4f0fb", "#a6accd", "#506477",
            "#5de4c7", "#1b1e28", "#78e9d0",
            "#d0679d", "#3a1e30", "#5de4c7", "#fffac2"),

        // ── Monokai ─────────────────────────────────────────────────────────────
        new("Monokai",
            "#272822", "#1e1f1c", "#171814",
            "#3e3d32", "#4e4d43", "#75715e",
            "#f8f8f2", "#e6e6e0", "#75715e",
            "#a6e22e", "#272822", "#bae055",
            "#f92672", "#3d1520", "#a6e22e", "#e6db74"),

        // ── Material ────────────────────────────────────────────────────────────
        new("Material Dark",
            "#212121", "#181818", "#121212",
            "#2e2e2e", "#424242", "#616161",
            "#eeffff", "#b0bec5", "#78909c",
            "#80cbc4", "#212121", "#99d5d0",
            "#ff5370", "#3d1a1e", "#c3e88d", "#ffcb6b"),

        new("Material Ocean",
            "#0f111a", "#090b10", "#050709",
            "#171922", "#212334", "#2f3248",
            "#eeffff", "#b0bec5", "#464b5d",
            "#84ffff", "#0f111a", "#9bffff",
            "#ff5370", "#2d1520", "#c3e88d", "#ffcb6b"),

        // ── Synthwave ───────────────────────────────────────────────────────────
        new("Synthwave",
            "#262335", "#1f1c2c", "#191621",
            "#3a3450", "#4a4464", "#5c5578",
            "#f0eff1", "#c4c0d0", "#8479a8",
            "#36f9f6", "#262335", "#6dfaf8",
            "#fe4450", "#3d1a30", "#72f1b8", "#fede5d"),

        // ── Cyberdream ──────────────────────────────────────────────────────────
        new("Cyberdream",
            "#16181a", "#0f1113", "#0c0e10",
            "#202225", "#2a2d30", "#36393d",
            "#ffffff", "#c8c9cb", "#56595c",
            "#57c7ff", "#16181a", "#7ad1ff",
            "#ff6e6e", "#3d1a1a", "#5af78e", "#f1ff5e"),

        // ── Oxocarbon ───────────────────────────────────────────────────────────
        new("Oxocarbon",
            "#161616", "#0e0e0e", "#080808",
            "#2e2e2e", "#393939", "#525252",
            "#f4f4f4", "#c6c6c6", "#6f6f6f",
            "#33b1ff", "#161616", "#55c0ff",
            "#ff8389", "#3d1a1e", "#42be65", "#f1c21b"),
    };

    public static AppTheme Default => All[0];

    public static AppTheme? Find(string name) => All.FirstOrDefault(t => t.Name == name);
    // Themes are served as data at GET /themes; the web client applies the colors as CSS vars
    // (store.applyThemeVars).
}
