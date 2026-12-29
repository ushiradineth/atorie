//! `/export`: one HTML file with three.js, `options.js` and the current config inlined, for OBS
//! "Local file" sources. It makes no network requests, so the Google Fonts link is removed.
//! The overlay's text is hidden in stream mode, so this does not change what is drawn.

use crate::config::Config;

const FONT_LINK: &str = "<link href=\"https://fonts.googleapis.com/css2?family=Grandstander:wght@500;700&display=swap\" rel=\"stylesheet\">";
const OPTIONS_TAG: &str = "<script src=\"options.js\"></script>";
const THREE_TAG: &str = "<script src=\"vendor/three.min.js\"></script>";
const MAIN_TAG: &str = "<script>";

pub fn build(page: &str, options: &str, three: &str, config: &Config) -> Result<String, String> {
    let json = serde_json::to_string(config).map_err(|e| e.to_string())?;
    // `<` cannot start a tag inside the script, whatever the config holds
    let json = json.replace('<', "\\u003c");

    // The main script is found first: the inlined libraries contain `<script>` too.
    let page = replace_once(page, FONT_LINK, "")?;
    let page = replace_once(
        &page,
        MAIN_TAG,
        &format!("<script>window.ATORIE_EXPORT={json};</script>\n{MAIN_TAG}"),
    )?;
    let page = replace_once(&page, OPTIONS_TAG, &inline(options)?)?;
    let page = replace_once(&page, THREE_TAG, &inline(three)?)?;
    Ok(page)
}

/// Fails rather than escape, so a file that contains `</script` can never break out of the tag.
fn inline(code: &str) -> Result<String, String> {
    if code.to_ascii_lowercase().contains("</script") {
        return Err("a script contains </script and cannot be inlined".into());
    }
    Ok(format!("<script>{code}</script>"))
}

fn replace_once(haystack: &str, needle: &str, with: &str) -> Result<String, String> {
    let count = haystack.matches(needle).count();
    if count != 1 {
        return Err(format!("expected exactly one {needle}, found {count}"));
    }
    Ok(haystack.replacen(needle, with, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "<head>\n<link href=\"https://fonts.googleapis.com/css2?family=Grandstander:wght@500;700&display=swap\" rel=\"stylesheet\">\n</head>\n<script src=\"options.js\"></script>\n<script src=\"vendor/three.min.js\"></script>\n<script>\nmain()\n</script>";

    #[test]
    fn inlines_everything_and_drops_the_network_font() {
        let mut config = Config::default();
        config.colors.insert("skin".into(), "#00ff00".into());
        let out = build(PAGE, "var opts=1;", "var three=2;", &config).unwrap();
        assert!(!out.contains("src=\""));
        assert!(!out.contains("https://"));
        assert!(out.contains("var opts=1;"));
        assert!(out.contains("var three=2;"));
        assert!(out.contains(r##""skin":"#00ff00""##));
        // the config must be set before the main script runs
        assert!(out.find("window.ATORIE_EXPORT").unwrap() < out.find("main()").unwrap());
    }

    #[test]
    fn angle_brackets_in_the_config_are_escaped() {
        // validated configs cannot hold `<`; this builds one that is not validated on purpose
        let mut config = Config::default();
        config.colors.insert("skin".into(), "</script><b>".into());
        let out = build(PAGE, "", "", &config).unwrap();
        let start = out.find("window.ATORIE_EXPORT=").unwrap() + "window.ATORIE_EXPORT=".len();
        let json = &out[start..start + out[start..].find(";</script>").unwrap()];
        assert!(!json.contains('<'));
        let parsed: serde_json::Value =
            serde_json::from_str(json).expect("the inlined config is valid JSON");
        assert_eq!(parsed["colors"]["skin"], "</script><b>");
    }

    #[test]
    fn a_missing_tag_is_an_error_not_a_partial_file() {
        let page = PAGE.replace(THREE_TAG, "");
        assert!(build(&page, "", "", &Config::default()).is_err());
    }

    #[test]
    fn script_end_tags_inside_inlined_code_are_refused() {
        assert!(build(PAGE, "x='</script>'", "", &Config::default()).is_err());
    }
}
