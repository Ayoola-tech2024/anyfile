use crate::{AnyfileError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeFilter {
    Gt(u64),
    Gte(u64),
    Lt(u64),
    Lte(u64),
    Eq(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryTerm {
    Text(String),
    Ext(String),
    Path(String),
    Size(SizeFilter),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedQuery {
    pub include: Vec<QueryTerm>,
    pub exclude: Vec<QueryTerm>,
}

impl ParsedQuery {
    pub fn is_empty(&self) -> bool {
        self.include.is_empty() && self.exclude.is_empty()
    }
}

/// Parses power-user search syntax:
/// - `ext:pdf`
/// - `size:>10mb`, `size:<500kb`, `size:>=1gb`, `size:<=1024`, `size:100b`
/// - `path:Downloads` or `path:"my docs"`
/// - `!term`, `!ext:tmp`, `!path:node_modules`
pub fn parse_query(input: &str) -> Result<ParsedQuery> {
    let mut parsed = ParsedQuery::default();
    let tokens = tokenize(input)?;

    for raw_token in tokens {
        let (negated, token) = if let Some(stripped) = raw_token.strip_prefix('!') {
            if stripped.is_empty() {
                continue;
            }
            (true, stripped)
        } else {
            (false, raw_token.as_str())
        };

        let term = if let Some(ext_val) = token.strip_prefix("ext:") {
            let clean = ext_val.trim().trim_start_matches('.').to_ascii_lowercase();
            if clean.is_empty() {
                return Err(AnyfileError::InvalidQuery(
                    "empty extension after `ext:`".to_string(),
                ));
            }
            QueryTerm::Ext(clean)
        } else if let Some(path_val) = token.strip_prefix("path:") {
            let clean = path_val.trim().to_ascii_lowercase();
            if clean.is_empty() {
                return Err(AnyfileError::InvalidQuery(
                    "empty path after `path:`".to_string(),
                ));
            }
            QueryTerm::Path(clean)
        } else if let Some(size_val) = token.strip_prefix("size:") {
            QueryTerm::Size(parse_size_filter(size_val)?)
        } else {
            QueryTerm::Text(token.to_ascii_lowercase())
        };

        if negated {
            parsed.exclude.push(term);
        } else {
            parsed.include.push(term);
        }
    }

    Ok(parsed)
}

fn tokenize(input: &str) -> Result<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;

    for ch in input.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
            }
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }

    if in_quotes {
        return Err(AnyfileError::InvalidQuery(
            "unclosed quote in query".to_string(),
        ));
    }

    if !current.is_empty() {
        tokens.push(current);
    }

    Ok(tokens)
}

fn parse_size_filter(raw: &str) -> Result<SizeFilter> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Err(AnyfileError::InvalidQuery(
            "empty value after `size:`".to_string(),
        ));
    }

    let (op, rest) = if let Some(r) = trimmed.strip_prefix(">=") {
        (">=", r)
    } else if let Some(r) = trimmed.strip_prefix("<=") {
        ("<=", r)
    } else if let Some(r) = trimmed.strip_prefix('>') {
        (">", r)
    } else if let Some(r) = trimmed.strip_prefix('<') {
        ("<", r)
    } else {
        ("=", trimmed.as_str())
    };

    let bytes = parse_byte_size(rest)?;
    match op {
        ">=" => Ok(SizeFilter::Gte(bytes)),
        "<=" => Ok(SizeFilter::Lte(bytes)),
        ">" => Ok(SizeFilter::Gt(bytes)),
        "<" => Ok(SizeFilter::Lt(bytes)),
        _ => Ok(SizeFilter::Eq(bytes)),
    }
}

fn parse_byte_size(raw: &str) -> Result<u64> {
    let split_idx = raw.find(|c: char| !c.is_ascii_digit()).unwrap_or(raw.len());
    let (num_part, unit_part) = raw.split_at(split_idx);
    if num_part.is_empty() {
        return Err(AnyfileError::InvalidQuery(format!(
            "invalid size number: `{raw}`"
        )));
    }
    let value: u64 = num_part
        .parse()
        .map_err(|_| AnyfileError::InvalidQuery(format!("invalid size number: `{raw}`")))?;

    let multiplier: u64 = match unit_part.trim() {
        "" | "b" => 1,
        "k" | "kb" => 1024,
        "m" | "mb" => 1024 * 1024,
        "g" | "gb" => 1024 * 1024 * 1024,
        "t" | "tb" => 1024 * 1024 * 1024 * 1024,
        other => {
            return Err(AnyfileError::InvalidQuery(format!(
                "unknown size unit: `{other}`"
            )))
        }
    };

    value
        .checked_mul(multiplier)
        .ok_or_else(|| AnyfileError::InvalidQuery("size filter overflows u64".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_structured_filters_and_exclusions() {
        let q = parse_query("ext:.PDF size:>10mb path:Downloads !node_modules \"tax invoice\"")
            .expect("valid query");
        assert_eq!(
            q.include,
            vec![
                QueryTerm::Ext("pdf".to_string()),
                QueryTerm::Size(SizeFilter::Gt(10 * 1024 * 1024)),
                QueryTerm::Path("downloads".to_string()),
                QueryTerm::Text("tax invoice".to_string()),
            ]
        );
        assert_eq!(q.exclude, vec![QueryTerm::Text("node_modules".to_string())]);
    }

    #[test]
    fn parses_size_comparisons() {
        let q = parse_query("size:>=500kb size:<=2gb size:100b").expect("valid sizes");
        assert_eq!(
            q.include,
            vec![
                QueryTerm::Size(SizeFilter::Gte(500 * 1024)),
                QueryTerm::Size(SizeFilter::Lte(2 * 1024 * 1024 * 1024)),
                QueryTerm::Size(SizeFilter::Eq(100)),
            ]
        );
    }

    #[test]
    fn rejects_invalid_queries() {
        assert!(parse_query("ext:").is_err());
        assert!(parse_query("size:>abc").is_err());
        assert!(parse_query("\"unclosed").is_err());
    }
}
