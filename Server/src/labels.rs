//! Label forms and lists, and which files a label may hold.

use super::pick::Refusal;
use super::*;

const ERROR: &str = "822220069";
/// The view every label had before views were looked at.
const OLD_VIEW: &str = "//depot/...";

fn plain(text: &'static str, name: &str) -> Refusal {
    (ERROR, text, vec![("name", name.to_string())])
}

fn wrong(why: Refusal) -> Vec<Refusal> {
    vec![(ERROR, "Error in label specification.", Vec::new()), why]
}

fn stored_name(st: &State, name: &str) -> Option<String> {
    stored_key(&st.label_specs, name)
        .or_else(|| stored_key(&st.labels, name))
        .or_else(|| stored_key(&st.label_revs, name))
}

/// Why a new label cannot have this name. Older ones keep theirs.
pub(super) fn bad_name(st: &State, name: &str) -> Option<Refusal> {
    if stored_name(st, name).is_some() {
        return None;
    }
    let text = if name.is_empty() {
        "Missing required field 'Label'."
    } else if name.contains(char::is_whitespace) {
        "Wrong number of words for field 'Label'."
    } else if name.contains(['@', '#']) {
        "Revision chars (@, #) not allowed in '%name%'."
    } else if name.contains('*') || name.contains("...") || name.contains("%%") {
        "Wildcards (*, %%%%x, ...) not allowed in '%name%'."
    } else if name.contains(',') {
        "Commas (,) not allowed in '%name%'."
    } else if name.starts_with('-') {
        "Initial dash character not allowed in '%name%'."
    } else if name.bytes().all(|byte| byte.is_ascii_digit()) {
        "Purely numeric name not allowed - '%name%'."
    } else if stored_key(&st.clients, name).is_some() {
        // `@name` could mean either.
        "%name% is a client, not a label."
    } else {
        return None;
    };
    Some(plain(text, name))
}

/// The view of a label nobody gave one: everything there is.
pub(super) fn whole_view(st: &State) -> String {
    let files = |kind: &str| matches!(kind, "" | "local" | "stream" | "import");
    let mut names: Vec<&str> = st.depots.values().filter(|d| files(&d.kind)).map(|d| d.name.as_str()).collect();
    names.push("depot");
    names.sort_unstable();
    names.dedup();
    names.iter().map(|name| format!("//{name}/...")).collect::<Vec<_>>().join("\n")
}

/// Whether a label with this view may hold the file. The last line that fits
/// decides.
// ponytail: a view that is still the old standard one holds files of every
// depot, since older labels do; a label meant for that depot only is not kept to it.
pub(super) fn in_view(view: &str, depot: &str) -> bool {
    if view.trim() == OLD_VIEW {
        return true;
    }
    let lines = view.lines().rev().map(|line| line.trim().trim_matches('"'));
    let mut lines = lines.map(|line| match line.strip_prefix('-') {
        Some(line) => (line.trim_matches('"'), false),
        None => (line, true),
    });
    let fits = |line: &str| match line.contains('*') || line.contains(".../") {
        true => depot_matches_strict(line, depot),
        false => depot_matches(line, depot),
    };
    lines.find(|(line, _)| !line.is_empty() && fits(line)).is_some_and(|(_, holds)| holds)
}

/// Why the files of this label cannot change.
pub(super) fn locked(spec: &LabelRecord) -> Option<Refusal> {
    let locked = spec.options.split_whitespace().any(|word| word == "locked");
    let text = "Can't modify locked label '%name%'.\nUse 'label' to change label options.";
    locked.then(|| plain(text, &spec.name))
}

const FIELDS: [&str; 9] =
    ["Label", "Update", "Access", "Owner", "Description", "Options", "Revision", "ServerID", "View"];

/// What is wrong with the fields of this form, whatever they say.
fn bad_field(form: &str) -> Option<Refusal> {
    let mut seen = Vec::new();
    for line in form.lines().filter(|line| !line.is_empty() && !line.starts_with([' ', '\t', '#', '\r'])) {
        let word = line.split_whitespace().next().unwrap_or_default();
        let Some((name, _)) = line.split_once(':').filter(|(name, _)| !name.contains(char::is_whitespace)) else {
            return Some(plain("Syntax error in '%name%'.", word));
        };
        if !FIELDS.contains(&name) {
            return Some(plain("Unknown field name '%name%'.", name));
        }
        if seen.contains(&name) {
            return Some(plain("Too many entries for field '%name%'.", name));
        }
        seen.push(name);
    }
    None
}

/// The options as they are stored. A word nobody knows is refused: a label
/// meant to be locked would be open without a word.
fn options(st: &State, text: &str) -> Result<String, Refusal> {
    let known = ["locked", "unlocked", "autoreload", "noautoreload"];
    if let Some(word) = text.split_whitespace().find(|word| !known.contains(word)) {
        return Err(plain("Invalid option '%name%' in label option field.", word));
    }
    let has = |name: &str| text.split_whitespace().any(|word| word == name);
    let lock = if has("locked") { "locked" } else { "unlocked" };
    let reload = if has("autoreload") { "autoreload" } else { "noautoreload" };
    if has("autoreload") && !st.depots.values().any(|depot| depot.kind == "unload") {
        return Err(plain("No unload depot has been defined for this server.", ""));
    }
    Ok(format!("{lock} {reload}"))
}

/// Stores the label of this form and returns its name.
pub(super) fn save(st: &mut State, user: &str, form: &str) -> Result<String, Vec<Refusal>> {
    if let Some(why) = bad_field(form) {
        return Err(wrong(why));
    }
    let name = spec_field(form, "Label").unwrap_or_default().trim().to_string();
    let collision = case_variant_key(&st.label_specs, &name)
        .or_else(|| case_variant_key(&st.labels, &name))
        .or_else(|| case_variant_key(&st.label_revs, &name));
    if let Some(existing) = collision {
        let text = "Label not saved: '%name%' names the existing label '%existing%' and differs only by case.";
        return Err(vec![("805379470", text, vec![("name", name), ("existing", existing)])]);
    }
    if let Some(why) = bad_name(st, &name) {
        return Err(wrong(why));
    }
    let old = stored_get(&st.label_specs, &name);
    if old.is_some_and(|old| old.owner != user) && !is_super_user(st, user) {
        return Err(vec![("805705769", "You don't have permission for this operation.", Vec::new())]);
    }
    // Dropping it would leave an empty label, and `sync @label` would then empty
    // the workspace.
    if spec_field(form, "Revision").is_some_and(|revision| !revision.trim().is_empty()) {
        let text = "Label not saved: the 'Revision' field is not supported. Tag the files instead.";
        return Err(vec![(ERROR, text, Vec::new())]);
    }
    let view = spec_field(form, "View").unwrap_or_default();
    let lines = view.lines().map(str::trim).filter(|line| !line.is_empty());
    let depots = whole_view(st);
    for line in lines.clone() {
        let path = line.trim_start_matches('-').trim_matches('"');
        if !path.starts_with("//") || (!line.contains('"') && line.contains(char::is_whitespace)) {
            return Err(wrong(plain("'%name%' is not a depot path.", line)));
        }
        // Lines the label had already may name a depot that is gone.
        let kept = old.is_some_and(|old| old.view.lines().any(|had| had.trim() == line));
        if !kept && !path.starts_with("//...") && !depots.lines().any(|depot| depot_matches(depot, path)) {
            return Err(wrong(plain("There is no depot for '%name%'.", line)));
        }
    }
    let view = lines.collect::<Vec<_>>().join("\n");
    let options = options(st, &spec_field(form, "Options").unwrap_or_default()).map_err(wrong)?;
    let spec = LabelRecord {
        name: name.clone(),
        owner: spec_field(form, "Owner").unwrap_or_else(|| user.to_string()),
        time: unix_now(),
        description: spec_field(form, "Description").unwrap_or_default(),
        options,
        view,
    };
    st.label_specs.insert(name.clone(), spec);
    Ok(name)
}

/// `label -d`: takes the label away, not the files in it.
pub(super) fn delete(st: &mut State, user: &str, name: &str, force: bool) -> Refusal {
    let Some(key) = stored_name(st, name) else {
        return plain("%name% - no such label.", name);
    };
    if let Some(spec) = st.label_specs.get(&key) {
        if spec.owner != user && !is_super_user(st, user) {
            return ("805705769", "You don't have permission for this operation.", Vec::new());
        }
        if locked(spec).is_some() && !force {
            return plain("Label '%name%' is locked and can't be deleted.", &key);
        }
    }
    st.labels.remove(&key);
    st.label_revs.remove(&key);
    st.label_specs.remove(&key);
    let values = vec![("domainType", "Label".to_string()), ("domainName", key)];
    ("301996260", "%domainType% %domainName% deleted.", values)
}

/// Keeps what `labels -u user -e name -E name -m most` asks for.
pub(super) fn filter(labels: &mut Vec<LabelRecord>, args: &[&[u8]]) {
    let value = |flag: &str| flag_value(args, flag);
    if let Some(user) = value("-u") {
        labels.retain(|label| label.owner == user);
    }
    if let Some(name) = value("-e") {
        labels.retain(|label| depot_matches_strict_exact(&name.replace("...", "*"), &label.name));
    }
    if let Some(name) = value("-E").map(|name| name.replace("...", "*").to_lowercase()) {
        labels.retain(|label| depot_matches_strict_exact(&name, &label.name.to_lowercase()));
    }
    let most = value("-m").and_then(|most| most.parse().ok()).filter(|most| *most > 0);
    labels.truncate(most.unwrap_or(usize::MAX));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(name: &str, options: &str, view: &str) -> String {
        format!("Label:\t{name}\n\nOwner:\tann\n\nOptions:\t{options}\n\nView:\n{view}\n")
    }

    #[test]
    fn a_form_is_checked_and_a_locked_label_kept() {
        let mut st = default_state();
        st.clients.insert("home".into(), "Client:\thome\n\nOwner:\tann\n".into());
        st.users.insert("root".into(), Default::default());
        assert_eq!(save(&mut st, "ann", &form("rel", "locked", "\t//depot/a/...")).unwrap(), "rel");
        for name in ["", "a b", "a@1", "a*", "a...", "12", "-x", "a,b", "home"] {
            assert!(save(&mut st, "ann", &form(name, "unlocked", "")).is_err(), "{name}");
        }
        for view in ["\tfoo", "\t//gone/...", "\t//depot/... //x/..."] {
            assert!(save(&mut st, "ann", &form("new", "unlocked", view)).is_err(), "{view}");
        }
        assert!(save(&mut st, "bob", &form("rel", "unlocked", "")).is_err());

        assert!(locked(&st.label_specs["rel"]).is_some());
        assert!(delete(&mut st, "ann", "rel", false).1.contains("locked"));
        assert!(delete(&mut st, "bob", "rel", true).1.contains("permission"));
        assert!(st.label_specs.contains_key("rel"));
        assert!(delete(&mut st, "ann", "rel", true).1.contains("deleted"));
        assert!(delete(&mut st, "ann", "rel", true).1.contains("no such"));
    }

    #[test]
    fn a_form_with_a_slip_is_refused_and_spaces_indent_too() {
        let mut st = default_state();
        for (given, stored) in [("locked", "locked noautoreload"), ("noautoreload", "unlocked noautoreload"), ("", "unlocked noautoreload")] {
            save(&mut st, "ann", &form("rel", given, "  //depot/a/...\n \t//depot/b/...")).unwrap();
            assert_eq!(st.label_specs["rel"].options, stored);
            assert_eq!(st.label_specs["rel"].view, "//depot/a/...\n//depot/b/...");
        }
        for slip in ["lockd", "Locked", "locked extra", "locked autoreload"] {
            assert!(save(&mut st, "ann", &form("rel", slip, "")).is_err(), "{slip}");
        }
        for slip in ["Bogus: 1", "//depot/a/...", "Owner: bob", "two words: x"] {
            let form = form("rel", "locked", "\t//depot/a/...") + slip + "\n";
            assert!(save(&mut st, "ann", &form).is_err(), "{slip}");
        }
        assert_eq!(st.label_specs["rel"].options, "unlocked noautoreload");
    }

    #[test]
    fn a_view_says_what_a_label_holds() {
        let view = "//depot/d/...\n-//depot/d/b\n\"//depot/my file\"";
        assert!(in_view(view, "//depot/d/a") && in_view(view, "//depot/my file"));
        assert!(!in_view(view, "//depot/d/b") && !in_view(view, "//depot/e"));
        let view = "//depot/.../a\n//depot/d/*";
        assert!(in_view(view, "//depot/x/y/a") && in_view(view, "//depot/d/b"));
        assert!(!in_view(view, "//depot/d/e/b"));
        assert!(!in_view("", "//depot/a") && in_view(OLD_VIEW, "//other/a"));
    }

    #[test]
    fn a_list_is_filtered() {
        let left = |args: &[&str]| -> String {
            let label = |(name, owner): (&str, &str)| LabelRecord {
                name: name.into(),
                owner: owner.into(),
                ..serde_json::from_str(r#"{"name":"","owner":""}"#).unwrap()
            };
            let mut labels: Vec<LabelRecord> = [("Rel1", "ann"), ("rel2", "bob"), ("x", "ann")].map(label).into();
            let args: Vec<&[u8]> = args.iter().map(|arg| arg.as_bytes()).collect();
            filter(&mut labels, &args);
            labels.iter().map(|label| format!("{} ", label.name)).collect()
        };
        assert_eq!(left(&[]), "Rel1 rel2 x ");
        assert_eq!(left(&["-u", "ann"]), "Rel1 x ");
        assert_eq!(left(&["-e", "r*"]), "rel2 ");
        assert_eq!(left(&["-E", "r*"]), "Rel1 rel2 ");
        assert_eq!(left(&["-m", "1"]), "Rel1 ");
    }
}
