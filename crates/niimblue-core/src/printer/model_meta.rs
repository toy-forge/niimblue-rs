//! Printer model metadata (reference: `printer_models` modelsLibrary).
//!
//! The model id is fetched with `PrinterInfo { type: ModelId }` and may be
//! returned in one or two bytes. The table below drives which print task
//! variant, print-head width, density range and paper direction to use.

use crate::model::PrintDirection;

use super::task::PrintTaskKind;

/// Static metadata for a known printer model.
#[derive(Debug, Clone, Copy)]
pub struct ModelMeta {
    pub name: &'static str,
    pub model_ids: &'static [u32],
    /// Dots per inch (hardware spec; kept with the model table for
    /// documentation and future per-model raster tuning).
    #[allow(dead_code)]
    pub dpi: u16,
    /// Print head dots — the number of nozzles; label width in that axis must
    /// not exceed it.
    pub printhead_pixels: u16,
    pub density_min: u8,
    pub density_max: u8,
    /// Reference default density (not applied automatically; the app config
    /// owns the effective value and only clamps to the model range).
    #[allow(dead_code)]
    pub density_default: u8,
    /// Reference default print direction for this model's labels.
    #[allow(dead_code)]
    pub direction_default: PrintDirection,
}

macro_rules! models {
    ($(($name:literal, $ids:expr, $dpi:expr, $head:expr, $dmin:literal, $dmax:literal, $ddef:literal, $dir:ident)),+ $(,)?) => {
        &[
            $(ModelMeta {
                name: $name,
                model_ids: $ids,
                dpi: $dpi,
                printhead_pixels: $head,
                density_min: $dmin,
                density_max: $dmax,
                density_default: $ddef,
                direction_default: PrintDirection::$dir,
            }),+
        ]
    };
}

/// Full supported models table (curated from the reference models library).
pub const MODELS: &[ModelMeta] = models![
    ("A1_PRO", &[7424], 300, 296, 1, 5, 3, Left),
    ("A20", &[2817], 203, 400, 1, 5, 3, Top),
    ("A203", &[2818], 203, 400, 1, 5, 3, Top),
    ("A63", &[2054], 300, 851, 1, 15, 10, Top),
    ("A8", &[256], 203, 576, 1, 5, 3, Top),
    ("A8_P", &[273], 203, 576, 1, 5, 3, Top),
    ("B1", &[4096], 203, 384, 1, 5, 3, Top),
    ("B1_PRO", &[4097], 300, 567, 1, 5, 3, Top),
    ("B1_SE", &[4098], 203, 384, 1, 5, 3, Top),
    ("B11", &[51457], 203, 384, 6, 15, 10, Top),
    ("B16", &[1792], 203, 96, 1, 3, 2, Left),
    ("B18", &[3584], 203, 96, 1, 3, 2, Left),
    ("B18S", &[3585], 203, 96, 1, 3, 2, Left),
    ("B2", &[6913], 203, 384, 1, 5, 3, Top),
    ("B2_PRO", &[6912], 300, 567, 1, 5, 3, Top),
    ("B203", &[2816], 203, 400, 1, 5, 3, Top),
    ("B21", &[768], 203, 384, 1, 5, 3, Top),
    ("B21_PRO", &[785], 300, 591, 1, 5, 3, Top),
    ("B21_C2B", &[771, 775], 203, 384, 1, 5, 3, Top),
    ("B21_L2B", &[769], 203, 384, 1, 5, 3, Top),
    ("B21S", &[777], 203, 384, 1, 5, 3, Top),
    ("B21S_C2B", &[776], 203, 384, 1, 5, 3, Top),
    ("B3", &[52993], 203, 600, 1, 5, 3, Top),
    ("B31", &[5632], 203, 600, 1, 5, 3, Top),
    ("B32", &[2049], 300, 851, 1, 15, 10, Top),
    ("B32R", &[2050], 300, 851, 1, 15, 10, Top),
    ("B3S", &[256, 260, 262], 203, 576, 1, 5, 3, Top),
    ("B3S_P", &[272], 203, 576, 1, 5, 3, Top),
    ("B4", &[6656], 203, 832, 1, 5, 3, Top),
    ("B4_PRO", &[6657], 300, 1229, 1, 5, 3, Top),
    ("B50", &[51713], 203, 400, 6, 15, 10, Top),
    ("B50W", &[51714], 203, 384, 6, 15, 10, Top),
    ("BETTY", &[2561], 203, 192, 1, 3, 2, Left),
    ("C1", &[5120], 300, 178, 1, 5, 3, Left),
    ("D101", &[2560], 203, 192, 1, 3, 2, Left),
    ("D11", &[512], 203, 96, 1, 3, 2, Left),
    ("D11_H", &[528], 300, 142, 1, 5, 3, Left),
    ("D11_PRO", &[531], 300, 142, 1, 5, 3, Left),
    ("D110", &[2304, 2305], 203, 96, 1, 3, 2, Left),
    ("D110_M", &[2320], 203, 96, 1, 5, 3, Left),
    ("D11S", &[514], 203, 96, 1, 3, 2, Left),
    ("EP1C", &[5121], 300, 178, 1, 5, 3, Left),
    ("EP2M_H", &[4610], 300, 567, 1, 5, 3, Top),
    ("EP3M", &[6402], 300, 851, 1, 15, 10, Top),
    ("ET10", &[5376], 203, 1600, 3, 3, 3, Top),
    ("FUST", &[513], 203, 96, 1, 5, 3, Left),
    ("H1", &[3840], 203, 96, 1, 3, 2, Left),
    ("H1S", &[4352], 203, 96, 1, 3, 2, Left),
    ("HI_D110", &[2305], 203, 120, 1, 3, 3, Left),
    ("HI_NB_D11", &[512], 203, 120, 1, 3, 2, Left),
    ("JC_M90", &[51461], 203, 384, 6, 15, 10, Top),
    ("JCB3S", &[256], 203, 576, 1, 5, 2, Top),
    ("K2", &[6144], 203, 448, 1, 5, 3, Top),
    ("K3", &[4864], 203, 640, 1, 5, 3, Top),
    ("K3_ITD", &[4868], 203, 640, 1, 5, 3, Top),
    ("K3_W", &[4865], 203, 640, 1, 5, 3, Top),
    ("K4", &[7168], 203, 832, 1, 15, 7, Top),
    ("M2_H", &[4608], 300, 567, 1, 5, 3, Top),
    ("M3", &[6400], 300, 851, 1, 15, 10, Top),
    ("MP3K", &[4866], 203, 640, 1, 5, 3, Top),
    ("MP3K_W", &[4867], 203, 640, 1, 5, 3, Top),
    ("N1", &[3586], 203, 96, 1, 3, 2, Left),
    ("P1", &[1024], 300, 697, 1, 5, 3, Left),
    ("P18", &[1026], 300, 662, 1, 5, 3, Left),
    ("P1S", &[1025], 300, 662, 1, 5, 3, Left),
    ("S1", &[51458], 203, 384, 6, 15, 10, Top),
    ("S3", &[51460], 203, 384, 6, 15, 10, Top),
    ("S6", &[261, 259, 258, 257], 203, 576, 1, 5, 3, Top),
    ("S6_P", &[274], 203, 600, 1, 5, 3, Top),
    ("T2S", &[53250], 203, 832, 1, 20, 15, Top),
    ("T6", &[51715], 203, 384, 6, 15, 10, Top),
    ("T7", &[51717], 203, 384, 6, 15, 10, Top),
    ("T8", &[51718], 300, 567, 6, 15, 10, Top),
    ("T8S", &[2053], 300, 851, 1, 15, 10, Top),
    ("TP2M_H", &[4609], 300, 591, 1, 5, 3, Top),
    ("Z401", &[2051], 300, 851, 1, 15, 10, Top),
];

/// Fallback metadata used when the model id is unknown.
pub const FALLBACK_META: ModelMeta = ModelMeta {
    name: "Unknown",
    model_ids: &[],
    dpi: 203,
    printhead_pixels: 384,
    density_min: 1,
    density_max: 5,
    density_default: 3,
    direction_default: PrintDirection::Top,
};

/// Look up metadata by model id. Falls back to [`FALLBACK_META`].
pub fn find_model(model_id: u32) -> &'static ModelMeta {
    MODELS
        .iter()
        .find(|m| m.model_ids.contains(&model_id))
        .unwrap_or(&FALLBACK_META)
}

/// Select the print task variant for a model, mirroring the reference
/// `modelPrintTasks` table. `protocol_version` is the Connect negotiation
/// result (1 = classic, 2 = new, 3 = v3); unknown uses `None`.
pub fn print_task_for(model_id: u32, protocol_version: Option<u8>) -> PrintTaskKind {
    let pv = protocol_version.unwrap_or(0);
    match model_id {
        // D11 family: protocol 1 = old task, otherwise D110 flow.
        512..=514 => {
            if pv <= 1 {
                PrintTaskKind::D11V1
            } else {
                PrintTaskKind::D110
            }
        }
        // B21 family.
        768 => PrintTaskKind::B21V1,    // B21
        769 => PrintTaskKind::B21L2B,   // B21_L2B
        771 | 775 => PrintTaskKind::B1, // B21_C2B
        777 => PrintTaskKind::D110,     // B21S
        776 => PrintTaskKind::D110,     // B21S_C2B
        785 => PrintTaskKind::D110MV4,  // B21_PRO
        // B1 family.
        4096 => {
            if pv >= 4 {
                PrintTaskKind::D110MV4
            } else {
                PrintTaskKind::B1
            }
        }
        4097 => PrintTaskKind::D110MV4, // B1_PRO
        4098 => PrintTaskKind::B1,      // B1_SE
        // D110 family.
        2304 | 2305 => {
            if pv >= 4 {
                PrintTaskKind::D110MV4
            } else {
                PrintTaskKind::D110
            }
        }
        2320 => {
            if pv >= 4 {
                PrintTaskKind::D110MV4
            } else {
                PrintTaskKind::B1
            }
        }
        // 300dpi siblings that use the v4 flow.
        528 => PrintTaskKind::D110MV4, // D11_H
        531 => PrintTaskKind::B1,      // D11_PRO is close to D11_H but not listed
        4608 => PrintTaskKind::B1,     // M2_H
        3586 => PrintTaskKind::B1,     // N1
        2560 => PrintTaskKind::B1,     // D101
        // Ribbon printer uses its own task.
        4352 => PrintTaskKind::H1S,
        // Unknown: new protocol printers are most likely B21V1-compatible.
        _ => {
            if pv >= 3 {
                PrintTaskKind::B21V1
            } else {
                PrintTaskKind::D110
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_common_models() {
        assert_eq!(find_model(512).name, "D11");
        assert_eq!(find_model(2304).name, "D110");
        assert_eq!(find_model(4096).name, "B1");
        assert_eq!(find_model(768).name, "B21");
    }

    #[test]
    fn unknown_model_falls_back() {
        let meta = find_model(9999);
        assert_eq!(meta.name, "Unknown");
        assert_eq!(meta.density_default, 3);
    }

    #[test]
    fn task_selection() {
        assert_eq!(print_task_for(512, Some(1)), PrintTaskKind::D11V1);
        assert_eq!(print_task_for(512, Some(2)), PrintTaskKind::D110);
        assert_eq!(print_task_for(4096, None), PrintTaskKind::B1);
        assert_eq!(print_task_for(4096, Some(4)), PrintTaskKind::D110MV4);
        assert_eq!(print_task_for(769, None), PrintTaskKind::B21L2B);
        assert_eq!(print_task_for(768, None), PrintTaskKind::B21V1);
        assert_eq!(print_task_for(4352, None), PrintTaskKind::H1S);
        assert_eq!(print_task_for(4242, Some(3)), PrintTaskKind::B21V1);
    }
}
