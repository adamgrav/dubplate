//! Filename templates share keys in both directions. No shell expansion.
use crate::{
    edit::{check_relative, validate},
    media::{Tags, Track},
};
use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use std::path::PathBuf;

#[derive(Clone, Debug)]
enum Part {
    Text(String),
    Field(String, usize),
}
pub struct Template {
    parts: Vec<Part>,
    levels: usize,
}
impl Template {
    pub fn parse(spec: &str) -> Result<Self> {
        ensure!(
            !spec.trim().is_empty() && spec.len() <= 1024,
            "Enter a filename pattern up to 1024 characters"
        );
        ensure!(
            !spec.starts_with('/') && !spec.ends_with('/') && !spec.contains("//"),
            "Use a relative path"
        );
        let levels = spec.matches('/').count() + 1;
        ensure!(levels <= 12, "Use up to twelve path components");
        let mut parts = vec![];
        let mut rest = spec;
        while let Some((before, tail)) = rest.split_once('{') {
            ensure!(!before.contains('}'), "Check the braces");
            if !before.is_empty() {
                parts.push(Part::Text(before.into()));
            }
            let (field, next) = tail.split_once('}').context("Expected a closing brace")?;
            let (key, width) = if let Some((key, n)) = field.split_once(':') {
                let w = n
                    .parse::<usize>()
                    .context("Use a number for padding, such as {track:02}")?;
                ensure!((1..=5).contains(&w), "Choose a width of 1–5 digits");
                (key, w)
            } else {
                (field, 0)
            };
            let mut k = key.to_ascii_uppercase();
            ensure!(
                !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
                "Invalid field {key}"
            );
            k = match k.as_str() {
                "TRACK" => "TRACKNUMBER".to_owned(),
                "DISC" => "DISCNUMBER".to_owned(),
                "YEAR" => "DATE".to_owned(),
                _ => k,
            };
            parts.push(Part::Field(k, width));
            rest = next;
        }
        ensure!(!rest.contains('}'), "Unexpected closing brace");
        if !rest.is_empty() {
            parts.push(Part::Text(rest.into()));
        }
        ensure!(
            parts.iter().any(|p| matches!(p, Part::Field(..))),
            "Add a field such as {{title}}"
        );
        Ok(Self { parts, levels })
    }
    pub fn render(&self, t: &Track, extension: &str) -> Result<PathBuf> {
        let mut output = String::new();
        for p in &self.parts {
            match p {
                Part::Text(x) => output.push_str(x),
                Part::Field(k, width) => {
                    let value = if k == "FILENAME" {
                        t.path
                            .file_stem()
                            .and_then(|v| v.to_str())
                            .unwrap_or_default()
                    } else {
                        t.get(k)
                    };
                    ensure!(!value.trim().is_empty(), "{} has no {k}", t.title());
                    if *width > 0 {
                        let n = value
                            .parse::<u32>()
                            .with_context(|| format!("{k} should be numeric"))?;
                        output.push_str(&format!("{n:0width$}"));
                    } else {
                        output.extend(value.trim().chars().map(|c| {
                            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                                '-'
                            } else {
                                c
                            }
                        }));
                    }
                }
            }
        }
        ensure!(
            extension.bytes().all(|b| b.is_ascii_alphanumeric()) && !extension.is_empty(),
            "Invalid file extension"
        );
        let path = PathBuf::from(format!("{output}.{extension}"));
        check_relative(&path)?;
        Ok(path)
    }
    pub fn extract(&self, t: &Track) -> Result<Tags> {
        let mut pattern = "^".to_owned();
        let mut keys = vec![];
        for part in &self.parts {
            match part {
                Part::Text(s) => pattern.push_str(&regex::escape(s)),
                Part::Field(key, width) => {
                    ensure!(
                        !keys.contains(key),
                        "Use each field once in a filename import"
                    );
                    if key == "FILENAME" {
                        bail!("Use a tag such as title when reading filenames");
                    }
                    keys.push(key.clone());
                    if *width > 0 {
                        pattern.push_str(&format!("([0-9]{{{width},}})"));
                    } else if matches!(
                        key.as_str(),
                        "TRACKNUMBER" | "DISCNUMBER" | "TRACKTOTAL" | "DISCTOTAL"
                    ) {
                        pattern.push_str("([0-9]+)");
                    } else {
                        pattern.push_str("([^/]+?)");
                    }
                }
            }
        }
        pattern.push('$');
        let mut pieces = t
            .path
            .ancestors()
            .skip(1)
            .take(self.levels - 1)
            .filter_map(|p| p.file_name().and_then(|v| v.to_str()))
            .collect::<Vec<_>>();
        pieces.reverse();
        pieces.push(
            t.path
                .file_stem()
                .and_then(|s| s.to_str())
                .context("Unsupported filename")?,
        );
        let path = pieces.join("/");
        let re = Regex::new(&pattern)?;
        let c = re
            .captures(&path)
            .with_context(|| format!("{path} does not match the pattern"))?;
        let mut tags = Tags::new();
        for (i, key) in keys.into_iter().enumerate() {
            let v = vec![c[i + 1].trim().to_string()];
            validate(&key, &v)?;
            tags.insert(key, v);
        }
        Ok(tags)
    }
}
