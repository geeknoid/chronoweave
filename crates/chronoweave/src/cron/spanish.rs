use super::{Label, Language};

/// Spanish words and names for schedule descriptions.
#[derive(Clone, Copy, Debug, Default)]
pub struct Spanish;

impl Language for Spanish {
    fn text(&self, label: Label) -> &str {
        match label {
            Label::Match => "Coincidir",
            Label::Seconds => "segundos",
            Label::Minutes => "minutos",
            Label::Hours => "horas",
            Label::Months => "meses",
            Label::Years => "años",
            Label::Days => "reglas de días",
            Label::Any => "cualquiera",
            Label::Or => "o",
            Label::And => "y",
            Label::LastDay => "último día del mes",
            Label::Nearest => "día hábil más cercano al día",
            Label::LastBusinessDay => "último día hábil del mes",
            Label::Last => "último",
            Label::Occurrence => "ocurrencia",
            Label::Of => "de",
            Label::Startup => "Ejecutar al iniciar; sin ocurrencias programadas",
        }
    }
    fn month(&self, index: u8) -> &str {
        [
            "enero",
            "febrero",
            "marzo",
            "abril",
            "mayo",
            "junio",
            "julio",
            "agosto",
            "septiembre",
            "octubre",
            "noviembre",
            "diciembre",
        ]
        .get(usize::from(index.wrapping_sub(1)))
        .copied()
        .unwrap_or("?")
    }
    fn weekday(&self, index: u8) -> &str {
        [
            "domingo",
            "lunes",
            "martes",
            "miércoles",
            "jueves",
            "viernes",
            "sábado",
        ]
        .get(usize::from(index))
        .copied()
        .unwrap_or("?")
    }
}
