//! Job forms, what `jobs -e` asks for, and which jobs a change fixes.

use super::pick::{date_seconds, Pick, Refusal};
use super::*;

const ERROR: &str = "822220069";
const FIELDS: [&str; 5] = ["Job", "Status", "User", "Date", "Description"];
/// The status of a fix that leaves its job as it is.
const SAME: &str = "same";

fn plain(text: &'static str, name: &str) -> Refusal {
    (ERROR, text, vec![("name", name.to_string())])
}

fn unknown(job: &str) -> Refusal {
    ("822220839", "Job '%job%' unknown - use 'job' to create it.", vec![("job", job.to_string())])
}

fn is_status(text: &str) -> bool {
    matches!(text, "open" | "suspended" | "closed")
}

/// Why a new job cannot have this name. Older ones keep theirs.
pub(super) fn bad_name(st: &State, name: &str) -> Option<Refusal> {
    let text = if stored_key(&st.jobs, name).is_some() {
        return None;
    } else if name.contains(['@', '#']) {
        "Revision chars (@, #) not allowed in '%name%'."
    } else if name.contains('*') || name.contains("...") || name.contains("%%") {
        "Wildcards (*, %%%%x, ...) not allowed in '%name%'."
    } else if name.starts_with('-') {
        "Initial dash character not allowed in '%name%'."
    } else if name.contains(char::is_whitespace) {
        "Wrong number of words for field 'Job'."
    } else {
        return None;
    };
    Some(plain(text, name))
}

/// Checks and stores the job of this form.
pub(super) fn save(st: &mut State, user: &str, form: &str) -> Result<Refusal, Vec<Refusal>> {
    let wrong = |why: Refusal| vec![(ERROR, "Error in job specification.", Vec::new()), why];
    let template = st.config.get("jobspec.template").cloned().unwrap_or_default();
    let mut seen = Vec::new();
    for line in form.lines().filter(|line| !line.starts_with([' ', '\t', '#'])) {
        let Some((name, _)) = line.split_once(':') else { continue };
        // A template of the user may have more fields. They are not stored.
        if !FIELDS.contains(&name) && !template.contains(&format!("{name}:")) {
            return Err(wrong(plain("Unknown field name '%name%'.", name)));
        }
        if seen.contains(&name) {
            return Err(wrong(plain("Too many entries for field '%name%'.", name)));
        }
        seen.push(name);
    }
    let field = |name: &str, usual: &str| {
        let text = spec_field(form, name).unwrap_or_default();
        // An old job may have a `#` in its name, but none after a space.
        let text = text.split(" #").next().unwrap_or_default().trim().to_string();
        if text.is_empty() { usual.to_string() } else { text }
    };
    let (name, owner) = (field("Job", "new"), field("User", user));
    let status = field("Status", "open").to_lowercase();
    if !is_status(&status) {
        return Err(wrong(plain("Value for field 'Status' must be one of open/suspended/closed.", &status)));
    }
    if owner.contains(char::is_whitespace) {
        return Err(wrong(plain("Wrong number of words for field 'User'.", &owner)));
    }
    if !seen.contains(&"Description") {
        return Err(wrong(plain("Missing required field 'Description'.", "")));
    }
    if let Some(existing) = case_variant_key(&st.jobs, &name) {
        let text = "Job '%name%' names the existing job '%existing%' and differs only by case.";
        return Err(vec![(ERROR, text, vec![("name", name), ("existing", existing)])]);
    }
    if let Some(why) = bad_name(st, &name) {
        return Err(wrong(why));
    }
    let name = if name == "new" {
        // Counted, so that the number of a deleted job is not used again.
        let last = st.counters.get("job").and_then(|last| last.parse::<u64>().ok());
        let mut number = last.unwrap_or(st.jobs.len() as u64).saturating_add(1);
        while st.jobs.contains_key(&format!("job{number:06}")) {
            number += 1;
        }
        st.counters.insert("job".to_string(), number.to_string());
        format!("job{number:06}")
    } else {
        stored_key(&st.jobs, &name).unwrap_or(name)
    };
    let description = spec_field(form, "Description").unwrap_or_default();
    let job = JobRecord { name: name.clone(), status, user: owner, time: unix_now(), description };
    let same = |old: &JobRecord| {
        (&old.status, &old.user, &old.description) == (&job.status, &job.user, &job.description)
    };
    if st.jobs.get(&name).is_some_and(same) {
        return Ok(("285219083", "Job %job% not changed.", vec![("job", name)]));
    }
    st.jobs.insert(name.clone(), job);
    Ok(("285219082", "Job %job% saved.", vec![("job", name)]))
}

/// `job -d`
pub(super) fn delete(st: &mut State, name: &str) -> Refusal {
    let Some(key) = stored_key(&st.jobs, name) else { return unknown(name) };
    let count = st.fixes.get(&key).map_or(0, Vec::len);
    if count > 0 {
        let text = "%job% has %count% fixes associated with it and can't be deleted.";
        return (ERROR, text, vec![("job", key), ("count", count.to_string())]);
    }
    st.jobs.remove(&key);
    st.fixes.remove(&key);
    ("285219084", "Job %job% deleted.", vec![("job", key)])
}

/// What `jobs -e` asks for.
enum Query {
    Word(String),
    Field(&'static str, Test, String),
    /// First and last second of the date.
    Date(Test, i64, i64),
    Not(Box<Query>),
    All(Vec<Query>),
    Any(Vec<Query>),
}

#[derive(Clone, Copy, PartialEq)]
enum Test {
    Is,
    Below,
    Above,
    NotAbove,
    NotBelow,
}

/// The words of a text in small letters: as they stand between spaces, and the
/// letters and digits in them.
fn words(text: &str) -> Vec<String> {
    let text = text.to_ascii_lowercase();
    let whole = text.split_whitespace();
    let parts = text.split(|c: char| !c.is_alphanumeric()).filter(|part| !part.is_empty());
    whole.chain(parts).map(str::to_string).collect()
}

/// Whether the word is the asked one, which may have `*` in it.
fn fits(asked: &str, word: &str) -> bool {
    let Some((start, rest)) = asked.split_once('*') else { return asked == word };
    let Some(mut left) = word.strip_prefix(start) else { return false };
    let mut parts: Vec<&str> = rest.split('*').collect();
    let end = parts.pop().unwrap_or_default();
    for part in parts {
        let Some(at) = left.find(part) else { return false };
        left = &left[at + part.len()..];
    }
    left.ends_with(end)
}

struct Reader<'a> {
    left: &'a str,
    depth: u32,
}

impl<'a> Reader<'a> {
    fn next(&mut self) -> Option<char> {
        self.left = self.left.trim_start();
        self.left.chars().next()
    }

    fn take(&mut self, mark: char) -> bool {
        let found = self.next() == Some(mark);
        if found {
            self.left = &self.left[mark.len_utf8()..];
        }
        found
    }

    fn unread<T>(&self) -> Result<T, Refusal> {
        Err(plain("Expression parse error at '%name%'.", self.left.trim()))
    }

    /// Terms side by side must all fit.
    fn query(&mut self) -> Result<Query, Refusal> {
        let mut terms = vec![self.either()?];
        while !matches!(self.next(), None | Some(')')) {
            terms.push(self.either()?);
        }
        all(terms)
    }

    fn either(&mut self) -> Result<Query, Refusal> {
        let mut terms = vec![self.both()?];
        while self.take('|') {
            terms.push(self.both()?);
        }
        if terms.len() > 1 && terms.iter().any(is_not) {
            return Err(lone_not());
        }
        Ok(if terms.len() > 1 { Query::Any(terms) } else { terms.remove(0) })
    }

    fn both(&mut self) -> Result<Query, Refusal> {
        let mut terms = vec![self.term()?];
        while self.take('&') {
            terms.push(self.term()?);
        }
        all(terms)
    }

    fn term(&mut self) -> Result<Query, Refusal> {
        let not = self.take('^');
        if not && self.next() == Some('^') {
            return Err(lone_not());
        }
        let term = if self.take('(') {
            self.depth += 1;
            if self.depth > 50 {
                return self.unread();
            }
            let inner = self.query()?;
            if !self.take(')') {
                return self.unread();
            }
            self.depth -= 1;
            inner
        } else {
            self.word_or_field()?
        };
        match (not, is_not(&term)) {
            (true, true) => Err(lone_not()),
            (true, false) => Ok(Query::Not(Box::new(term))),
            (false, _) => Ok(term),
        }
    }

    fn word(&mut self) -> Result<String, Refusal> {
        self.next();
        let mut word = String::new();
        let mut chars = self.left.char_indices();
        let mut end = self.left.len();
        while let Some((at, mut c)) = chars.next() {
            if c.is_whitespace() || "()&|^=<>~".contains(c) {
                end = at;
                break;
            }
            if c == '\\' {
                c = chars.next().map_or(c, |(_, next)| next);
            }
            word.push(c);
        }
        if word.is_empty() {
            return self.unread();
        }
        self.left = &self.left[end..];
        Ok(word.to_ascii_lowercase().replace("...", "*"))
    }

    fn word_or_field(&mut self) -> Result<Query, Refusal> {
        let word = self.word()?;
        let test = match (self.take('='), self.take('<'), self.take('>')) {
            (true, false, false) => Test::Is,
            (false, true, false) if self.left.starts_with('=') => Test::NotAbove,
            (false, true, false) => Test::Below,
            (false, false, true) if self.left.starts_with('=') => Test::NotBelow,
            (false, false, true) => Test::Above,
            (false, false, false) => return Ok(Query::Word(word)),
            _ => return self.unread(),
        };
        if matches!(test, Test::NotAbove | Test::NotBelow) {
            self.take('=');
        }
        let Some(field) = FIELDS.into_iter().find(|field| field.eq_ignore_ascii_case(&word)) else {
            return Err(plain("Unknown field name '%name%'.", &word));
        };
        let value = self.word()?;
        if field != "Date" {
            return Ok(Query::Field(field, test, value));
        }
        if value.bytes().all(|byte| byte.is_ascii_digit()) {
            let second = value.parse().unwrap_or(i64::MAX);
            return Ok(Query::Date(test, second, second));
        }
        let (day, _) = value.split_once(':').unwrap_or((&value, ""));
        let whole = match day.split(['/', '-']).count() {
            2 => format!("{value}/1"),
            _ => value.clone(),
        };
        let first = match value.as_str() {
            "now" => Some(unix_now()),
            _ => date_seconds(&whole.replace('-', "/")),
        };
        let Some(first) = first else {
            return Err(plain("Invalid date '%name%'.", &value));
        };
        let day = value != "now" && !value.contains(':');
        Ok(Query::Date(test, first, if day { first + 86_399 } else { first }))
    }
}

fn is_not(query: &Query) -> bool {
    matches!(query, Query::Not(_))
}

/// `^` only takes away from something else.
fn lone_not() -> Refusal {
    plain("Can't handle ^ (not) operator there.", "")
}

fn all(mut terms: Vec<Query>) -> Result<Query, Refusal> {
    match terms.len() {
        1 => Ok(terms.remove(0)),
        _ if is_not(&terms[0]) && is_not(&terms[1]) => Err(lone_not()),
        _ => Ok(Query::All(terms)),
    }
}

fn read_query(text: &str) -> Result<Query, Refusal> {
    let mut reader = Reader { left: text, depth: 0 };
    let query = reader.query()?;
    if reader.next().is_some() {
        return reader.unread();
    }
    if is_not(&query) {
        return Err(lone_not());
    }
    Ok(query)
}

impl Query {
    /// `words` belong to the job: those of its name, status, user and description.
    fn holds(&self, job: &JobRecord, words: &[(&str, Vec<String>)]) -> bool {
        match self {
            Query::Word(asked) => words.iter().any(|(_, words)| words.iter().any(|word| fits(asked, word))),
            Query::Field(field, test, asked) => {
                let holds = |word: &String| match test {
                    Test::Is => fits(asked, word),
                    Test::Below => word < asked,
                    Test::Above => word > asked,
                    Test::NotAbove => word <= asked,
                    Test::NotBelow => word >= asked,
                };
                words.iter().any(|(name, words)| name == field && words.iter().any(holds))
            }
            Query::Date(test, first, last) => match test {
                Test::Is => (first..=last).contains(&&job.time),
                Test::Below => job.time < *first,
                Test::Above => job.time > *last,
                Test::NotAbove => job.time <= *last,
                Test::NotBelow => job.time >= *first,
            },
            Query::Not(query) => !query.holds(job, words),
            Query::All(list) => list.iter().all(|query| query.holds(job, words)),
            Query::Any(list) => list.iter().any(|query| query.holds(job, words)),
        }
    }
}

/// How many rows `-m` allows; 0 is all of them.
fn most(args: &[&[u8]]) -> Result<usize, Refusal> {
    match flag_value(args, "-m").map(|most| (most.parse::<usize>(), most)) {
        None | Some((Ok(0), _)) => Ok(usize::MAX),
        Some((Ok(most), _)) => Ok(most),
        Some((Err(_), typed)) => Err(plain("Option -m needs a number, not '%name%'.", &typed)),
    }
}

/// The changes that touched the files named after the options, if any are.
fn touching(
    state: &Arc<RwLock<State>>,
    root: &str,
    (client, user, cwd): (&str, &str, &str),
    args: &[&[u8]],
) -> Result<Option<HashSet<u32>>, Refusal> {
    let named = file_operands(args, &["-m", "-e", "-c", "-j"]);
    if args.contains(&b"-i".as_slice()) {
        return Err(plain("Option -i is not supported here.", ""));
    }
    if named.is_empty() {
        return Ok(None);
    }
    ensure_snapshot_files(state, root);
    let mut changes = HashSet::new();
    for typed in named {
        let pick = Pick::parse(&state.read_ok(), client, cwd, &typed)?;
        pick.load(state, root, true);
        let st = state.read_ok();
        for (depot, file) in pick.files(&st) {
            if has_list_access(&st, user, depot) {
                changes.extend(pick.revisions(&st, depot, file, true).into_iter().map(|(_, _, change)| change));
            }
        }
    }
    Ok(Some(changes))
}

/// The jobs `jobs` with these arguments asks for.
pub(super) fn list(
    state: &Arc<RwLock<State>>,
    root: &str,
    asker: (&str, &str, &str),
    args: &[&[u8]],
) -> Result<Vec<JobRecord>, Refusal> {
    let most = most(args)?;
    let query = match flag_value(args, "-e") {
        Some(text) => Some(read_query(&text)?),
        None if args.contains(&b"-e".as_slice()) => return Err(plain("Option -e needs an expression.", "")),
        None => None,
    };
    let changes = touching(state, root, asker, args)?;
    let st = state.read_ok();
    let wanted = |job: &&JobRecord| {
        let fixed = |changes: &HashSet<u32>| {
            st.fixes.get(&job.name).is_some_and(|fixes| fixes.iter().any(|fix| changes.contains(&fix.change)))
        };
        let holds = |query: &Query| {
            let texts = [&job.name, &job.status, &job.user, &job.description];
            let names = ["Job", "Status", "User", "Description"];
            let words: Vec<_> = names.into_iter().zip(texts.map(|text| words(text))).collect();
            query.holds(job, &words)
        };
        changes.as_ref().is_none_or(fixed) && query.as_ref().is_none_or(holds)
    };
    let mut jobs: Vec<&JobRecord> = st.jobs.values().filter(wanted).collect();
    jobs.sort_by(|a, b| a.name.cmp(&b.name));
    if args.contains(&b"-r".as_slice()) {
        jobs.reverse();
    }
    jobs.truncate(most);
    Ok(jobs.into_iter().cloned().collect())
}

/// The fixes `fixes` with these arguments asks for, with the names of the jobs.
pub(super) fn fixes(
    state: &Arc<RwLock<State>>,
    root: &str,
    asker: (&str, &str, &str),
    args: &[&[u8]],
) -> Result<Vec<(String, FixRecord)>, Refusal> {
    let most = most(args)?;
    let change = match flag_value(args, "-c") {
        // No job is ever fixed by files that have no number yet.
        Some(change) if change == "default" => Some(0),
        Some(change) => Some(change_number(&change)?),
        None => None,
    };
    let job = flag_value(args, "-j");
    let changes = touching(state, root, asker, args)?;
    let st = state.read_ok();
    let mut rows = Vec::new();
    for (name, list) in st.fixes.iter().filter(|(name, _)| st.jobs.contains_key(*name)) {
        if job.as_ref().is_some_and(|job| !names_equal(name, job)) {
            continue;
        }
        let list = list.iter().filter(|fix| change.is_none_or(|change| fix.change == change));
        let list = list.filter(|fix| changes.as_ref().is_none_or(|changes| changes.contains(&fix.change)));
        rows.extend(list.map(|fix| (name.clone(), fix.clone())));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.change.cmp(&a.1.change)));
    rows.truncate(most);
    Ok(rows)
}

fn change_number(text: &str) -> Result<u32, Refusal> {
    let number = text.parse().ok().filter(|number| *number > 0);
    number.ok_or_else(|| plain("Invalid changelist number '%name%'.", text))
}

/// `fix`: one line for each job.
pub(super) fn fix(st: &mut State, user: &str, client: &str, args: &[&[u8]]) -> Result<Vec<Refusal>, Refusal> {
    let jobs = command_operands(args, &["-c", "-s"]);
    let (Some(change), false) = (flag_value(args, "-c"), jobs.is_empty()) else {
        return Err(plain("Name a change and a job: fix [-d] [-s status] -c change job ...", ""));
    };
    let number = match change.as_str() {
        "default" => 0,
        text => change_number(text)?,
    };
    let Some(known) = st.changes.get(&number) else {
        return Err(plain("Change %name% unknown.", &change));
    };
    let submitted = is_submitted(known);
    let asked = flag_value(args, "-s");
    if asked.as_ref().is_some_and(|status| !is_status(&status.to_lowercase()) && status != SAME) {
        return Err((ERROR, "Job fix status must be one of open/suspended/closed.", Vec::new()));
    }
    let away = args.contains(&b"-d".as_slice());
    let mut said = Vec::new();
    for job in jobs {
        let key = stored_key(&st.jobs, &job).or_else(|| stored_key(&st.fixes, &job).filter(|_| away));
        let Some(key) = key else {
            said.push(unknown(&job));
            continue;
        };
        let place = format!("change {number}");
        if away {
            said.push(match unfix(st, &key, number) {
                true => ("301996270", "Deleted fix %job% by %change%.", vec![("job", key), ("change", place)]),
                false => (ERROR, "No such fix.", Vec::new()),
            });
            continue;
        }
        let status = asked.as_ref().map_or("closed".to_string(), |status| status.to_lowercase());
        let fix = FixRecord {
            change: number,
            status: status.clone(),
            user: user.to_string(),
            client: client.to_string(),
            time: unix_now(),
            asked: asked.is_some(),
        };
        put(st, &key, fix, submitted);
        let values = vec![("job", key), ("change", place), ("status", status)];
        said.push(("318773484", "%job% fixed by %change% (%status%).", values));
    }
    Ok(said)
}

fn is_submitted(change: &ChangeRecord) -> bool {
    matches!(change.status.as_str(), "" | "submitted")
}

/// Stores a fix in place of the one this job has for the same change.
fn put(st: &mut State, job: &str, fix: FixRecord, submitted: bool) {
    if submitted {
        settle(st, job, &fix);
    }
    let list = st.fixes.entry(job.to_string()).or_insert_with(Vec::new);
    list.retain(|old| old.change != fix.change);
    list.push(fix);
}

fn unfix(st: &mut State, job: &str, change: u32) -> bool {
    let Some(list) = st.fixes.get_mut(&job.to_string()) else { return false };
    let before = list.len();
    list.retain(|fix| fix.change != change);
    let (left, gone) = (list.len(), list.len() != before);
    if left == 0 {
        st.fixes.remove(job);
    }
    gone
}

/// Gives the job the status its fix names.
fn settle(st: &mut State, job: &str, fix: &FixRecord) {
    if fix.status != SAME {
        if let Some(job) = st.jobs.get_mut(&job.to_string()) {
            job.status = fix.status.clone();
        }
    }
}

/// The names of the jobs a change fixes.
pub(super) fn of_change(st: &State, change: u32) -> Vec<String> {
    let fixes = st.fixes.iter().filter(|(_, list)| list.iter().any(|fix| fix.change == change));
    let mut names: Vec<String> = fixes.map(|(name, _)| name.clone()).collect();
    names.sort();
    names
}

/// The change is submitted: its fixes take effect.
pub(super) fn submitted(st: &mut State, change: u32) {
    for job in of_change(st, change) {
        let Some(list) = st.fixes.get_mut(&job) else { continue };
        let Some(fix) = list.iter_mut().find(|fix| fix.change == change) else { continue };
        // Older fixes of a pending change all say so, whatever was meant.
        if fix.status == "open" && !fix.asked {
            fix.status = "closed".to_string();
        }
        let fix = fix.clone();
        settle(st, &job, &fix);
    }
}

/// The start of a description, for one line.
pub(super) fn start_of(description: &str) -> String {
    format!("{} ", one_line(description)).chars().take(31).collect()
}

/// The `Jobs` field of a change form, empty if there are none.
pub(super) fn form_field(st: &State, change: u32) -> String {
    let jobs = of_change(st, change);
    let line = |name: &String| {
        let text = st.jobs.get(name).map(|job| start_of(&job.description)).unwrap_or_default();
        format!("\t{name}\t# {text}\n")
    };
    if jobs.is_empty() { String::new() } else { format!("\nJobs:\n{}", jobs.iter().map(line).collect::<String>()) }
}

/// The jobs a change form lists; `None` leaves the fixes as they are.
pub(super) fn in_form(st: &State, form: &str) -> Result<Option<Vec<String>>, Refusal> {
    let Some(text) = spec_field(form, "Jobs") else {
        // Clients of ours before round 51 do not know the field.
        return Ok(FOREIGN.with(|foreign| foreign.get()).then(Vec::new));
    };
    let mut jobs = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let name = line.split("\t#").next().and_then(|name| name.split(" #").next()).unwrap_or(line).trim();
        jobs.push(stored_key(&st.jobs, name).ok_or_else(|| unknown(name))?);
    }
    Ok(Some(jobs))
}

/// Makes the change fix just these jobs. Returns how many came and went.
pub(super) fn set_for_change(
    st: &mut State,
    change: u32,
    jobs: &[String],
    (user, client): (&str, &str),
) -> (usize, usize) {
    let had = of_change(st, change);
    let submitted = st.changes.get(&change).is_some_and(is_submitted);
    let mut added = 0;
    for job in jobs.iter().filter(|job| !had.contains(job)) {
        let (status, time) = ("closed".to_string(), unix_now());
        let (user, client) = (user.to_string(), client.to_string());
        put(st, job, FixRecord { change, status, user, client, time, asked: false }, submitted);
        added += 1;
    }
    let gone = had.iter().filter(|job| !jobs.contains(job));
    (added, gone.filter(|job| unfix(st, job, change)).count())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(name: &str, status: &str, user: &str, text: &str) -> String {
        format!("Job:\t{name}\n\nStatus:\t{status}\n\nUser:\t{user}\n\nDescription:\n\t{text}\n")
    }

    #[test]
    fn a_form_is_checked() {
        let mut st = default_state();
        assert_eq!(save(&mut st, "ann", &form("new", "OPEN", "ann", "a")).unwrap().2[0].1, "job000001");
        assert_eq!(st.jobs["job000001"].status, "open");
        assert!(save(&mut st, "ann", &form("job000001", "open", "ann", "a")).unwrap().1.contains("not changed"));
        assert!(delete(&mut st, "job000001").1.contains("deleted"));
        // The number is not used again.
        assert_eq!(save(&mut st, "ann", &form("new", "open", "ann", "a")).unwrap().2[0].1, "job000002");
        for name in ["a b", "a@1", "a#1", "a*", "a...", "-x"] {
            assert!(save(&mut st, "ann", &form(name, "open", "ann", "")).is_err(), "{name}");
        }
        assert!(save(&mut st, "ann", &form("x", "wrong", "ann", "")).is_err());
        assert!(save(&mut st, "ann", &form("x", "open", "ann bob", "")).is_err());
        assert!(save(&mut st, "ann", "Job:\tx\n").is_err());
        assert!(save(&mut st, "ann", &(form("x", "open", "ann", "") + "Zork:\t1\n")).is_err());
        assert!(save(&mut st, "ann", &(form("x", "open", "ann", "") + "Job:\ty\n")).is_err());
        assert_eq!(st.jobs.len(), 1);
        // The usual form of ours has no user in it.
        save(&mut st, "ann", "Job:\tx # me\n\nDescription:\n\ta: b # c\n").unwrap();
        assert_eq!((st.jobs["x"].user.as_str(), st.jobs["x"].description.as_str()), ("ann", "a: b # c"));
    }

    #[test]
    fn a_query_finds_jobs() {
        let mut st = default_state();
        for (name, status, user, text) in [
            ("a1", "open", "ann", "Crash when saving the file-name in main.rs quickly"),
            ("a2", "closed", "bob", "crash on start\n\tsaving works"),
            ("a3", "suspended", "ann", "The colour is wrong; see bug-12 (old)"),
            ("a4", "open", "cy", "it costs a|b 100% &more"),
        ] {
            save(&mut st, "ann", &form(name, status, user, text)).unwrap();
        }
        let state = Arc::new(RwLock::new(st));
        let ask = |text: &str| -> String {
            let args = [b"-e".as_slice(), text.as_bytes()];
            match list(&state, "", ("c", "ann", "/"), &args) {
                Ok(jobs) => jobs.iter().map(|job| job.name.clone()).collect::<Vec<_>>().join(" "),
                Err(why) => why.1.split(['\'', '.']).next().unwrap_or_default().trim().to_string(),
            }
        };
        // What the reference server answered.
        for (text, found) in [
            ("CRASH", "a1 a2"),
            ("cra*", "a1 a2"),
            ("c*h", "a1 a2"),
            ("sav...", "a1 a2"),
            ("cras", ""),
            ("*", "a1 a2 a3 a4"),
            ("saving | wrong", "a1 a2 a3"),
            ("crash ^start", "a1"),
            ("^start & crash", "a1"),
            ("crash (^start)", "a1"),
            ("(crash|wrong) user=ann", "a1 a3"),
            ("wrong | crash & start", "a2 a3"),
            ("wrong | crash start", "a2"),
            ("status=open user=ann|user=bob", "a1"),
            ("Status = OPEN", "a1 a4"),
            ("status=op", ""),
            ("job>=a2", "a2 a3 a4"),
            ("job<a2", "a1"),
            ("name", "a1"),
            ("main.rs", "a1"),
            ("wrong;", "a3"),
            ("bug", "a3"),
            ("\\(old\\)", "a3"),
            ("a\\|b", "a4"),
            ("status=open&user=cy", "a4"),
            ("date>=2020/01/01", "a1 a2 a3 a4"),
            ("date<2020/01", ""),
            ("^crash", "Can"),
            ("crash | ^start", "Can"),
            ("^a ^b c", "Can"),
            ("^^a b", "Can"),
            ("zork=1", "Unknown field name"),
            ("date=x", "Invalid date"),
            ("", "Expression parse error at"),
            ("()", "Expression parse error at"),
            ("(crash", "Expression parse error at"),
            ("crash)", "Expression parse error at"),
            ("| crash", "Expression parse error at"),
            ("status==open", "Expression parse error at"),
            ("status=", "Expression parse error at"),
        ] {
            assert_eq!(ask(text), found, "{text}");
        }
        assert_eq!(ask(&"(".repeat(100_000)), "Expression parse error at");
        assert_eq!(ask(&"crash ".repeat(100_000)), "a1 a2");
    }

    #[test]
    fn a_fix_takes_effect_when_its_change_is_submitted() {
        let mut st = default_state();
        for name in ["a", "b", "c", "d"] {
            save(&mut st, "ann", &form(name, "open", "ann", "text")).unwrap();
        }
        let change = |status: &str| -> ChangeRecord {
            let text = format!(r#"{{"number":7,"user":"ann","client":"c","time":1,"description":"","files":[],"status":"{status}"}}"#);
            serde_json::from_str(&text).unwrap()
        };
        st.changes.insert(7, change("pending"));
        let fix = |st: &mut State, args: &[&str]| {
            let args: Vec<&[u8]> = args.iter().map(|arg| arg.as_bytes()).collect();
            super::fix(st, "ann", "c", &args).map(|said| said.iter().map(|line| line.1).collect::<String>())
        };
        for args in [&["a"][..], &["-c", "7"], &["-c", "x", "a"], &["-c", "9", "a"], &["-s", "bad", "-c", "7", "a"]] {
            assert!(fix(&mut st, args).is_err(), "{args:?}");
        }
        assert!(fix(&mut st, &["-c", "7", "a", "nope"]).unwrap().contains("unknown"));
        fix(&mut st, &["-s", "same", "-c", "7", "b"]).unwrap();
        fix(&mut st, &["-s", "suspended", "-c", "7", "c"]).unwrap();
        fix(&mut st, &["-c", "7", "d"]).unwrap();
        assert!(delete(&mut st, "d").1.contains("can't be deleted"));
        assert!(fix(&mut st, &["-d", "-c", "7", "d"]).unwrap().contains("Deleted"));
        assert!(fix(&mut st, &["-d", "-c", "7", "d"]).unwrap().contains("No such"));
        // One that was stored before the status meant anything.
        st.fixes.get_mut(&"a".to_string()).unwrap()[0].status = "open".to_string();
        assert!(st.jobs.values().all(|job| job.status == "open"));

        assert_eq!(form_field(&st, 7), "\nJobs:\n\ta\t# text \n\tb\t# text \n\tc\t# text \n");
        st.changes.insert(7, change("submitted"));
        submitted(&mut st, 7);
        let status = |name: &str| st.jobs[name].status.clone();
        assert_eq!(["a", "b", "c", "d"].map(status), ["closed", "open", "suspended", "open"]);

        assert_eq!(in_form(&st, "Jobs:\n\tb\t# text\n\td # x\n").unwrap(), Some(vec!["b".into(), "d".into()]));
        assert!(in_form(&st, "Jobs:\n\tnope\n").is_err());
        assert_eq!(set_for_change(&mut st, 7, &["b".into(), "d".into()], ("ann", "c")), (1, 2));
        assert_eq!((of_change(&st, 7), st.jobs["d"].status.as_str()), (vec!["b".to_string(), "d".to_string()], "closed"));
    }
}
