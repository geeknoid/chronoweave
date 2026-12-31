pub(crate) fn valid_time_zone_label(label: &str) -> bool {
    !label.is_empty() && !label.contains('"') && !label.bytes().any(|byte| byte.is_ascii_control())
}
