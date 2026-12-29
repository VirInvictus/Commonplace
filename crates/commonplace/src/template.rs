/// Substitute tokens from the original template in one pass.
pub fn fill(mut template: &str, opening: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    while let Some(at) = template.find(opening) {
        out.push_str(&template[..at]);
        template = &template[at..];
        if let Some((tail, value)) = values
            .iter()
            .find_map(|(token, value)| template.strip_prefix(token).map(|tail| (tail, *value)))
        {
            out.push_str(value);
            template = tail;
        } else {
            out.push_str(opening);
            template = &template[opening.len()..];
        }
    }
    out.push_str(template);
    out
}
