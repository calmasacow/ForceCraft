//! Independently written headers for the standard specification forms.
//!
//! The field names, their order and the accepted values are compatibility
//! requirements; the surrounding prose is original ForceCraft text. Never
//! replace these blocks with vendor help output. See `docs/clean-room.md`.
//!
//! `canonicalize` installs the maintained header block ahead of a generated
//! form and applies the form whitespace rules (one blank line after the block,
//! exactly one blank line between fields, no extra blank line at the end).

pub const CLIENT: &str = "# A ForceCraft Client Specification.
#
#  Client:      Workspace name.
#  Update:      Time this form was last written.
#  Access:      Time the workspace was last used.
#  Owner:       The user that owns the workspace.
#  Host:        Optional host name that restricts use of the workspace.
#  Description: Free-form note for this workspace.
#  Root:        Local directory that holds the workspace files.
#  AltRoots:    Up to two alternate local roots.
#  Options:     Workspace flags:
#                      [no]allwrite [no]clobber [no]compress
#                      [un]locked [no]modtime [no]rmdir [no]altsync
#  SubmitOptions:
#                      submitunchanged/submitunchanged+reopen
#                      revertunchanged/revertunchanged+reopen
#                      leaveunchanged/leaveunchanged+reopen
#  LineEnd:     Line-ending mode: local/unix/mac/win/share.
#  Type:        Workspace type: writeable/readonly/graph/partitioned/
#                                   partitioned-jnl.
#  ServerID:    Optional server binding for the workspace.
#  View:        Depot-to-workspace mapping lines.
#  ChangeView:  Optional lines that restrict the workspace to changelists.
#  LimitView:   Optional extra restriction on the View. Uses client or depot
#               syntax, not a mixture of both.
#  Stream:      Optional stream that supplies the workspace view. When set,
#               the View is replaced by the stream view when the form is saved.
#  StreamAtChange:  Optional changelist for a back-in-time stream view
#                   (requires Stream). Submits are disabled in that mode.
";

pub const LABEL: &str = "# A ForceCraft Label Specification.
#
#  Label:       Label name.
#  Update:      Time this form was last written.
#  Access:      Time the label was last synchronized.
#  Owner:       The user that created the label.
#  Description: Free-form note for this label.
#  Options:     Label flags: [un]locked, [no]autoreload.
#  Revision:    Optional revision range for an automatic label.
#  ServerID:    Optional server binding for the label.
#  View:        Depot mapping lines that select label content.
";

pub const BRANCH: &str = "# A ForceCraft Branch Specification.
#
#  Branch:      Branch name.
#  Update:      Time this form was last written.
#  Access:      Time the branch was last used for integration.
#  Owner:       The user that created the branch.
#  Description: Free-form note for this branch.
#  Options:     Branch flags: [un]locked.
#  View:        Source-to-target depot mapping lines.
";

pub const JOB: &str = "# A ForceCraft Job Specification.
#
#  Job:         Job name. The literal 'new' allocates a sequence number.
#  Status:      open, closed or suspended; this may be changed.
#  User:        The user that created the job; this may be changed.
#  Date:        Time this form was last written.
#  Description: Required free-form job notes.
";

pub const DEPOT: &str = "# A ForceCraft Depot Specification.
#
#  Depot:       Depot name.
#  Owner:       The user that created the depot.
#  Date:        Time this form was last written.
#  Description: Free-form note for this depot.
#  Type:        Depot kind: local, remote, stream, spec, archive, tangent,
#               unload, extension, trait or graph. The default is local.
#  Address:     Connection address for a remote depot.
#  Suffix:      Suffix applied to saved specs (spec depots).
#  StreamDepth: Stream depth for this depot (stream depots).
#  Map:         Path translation rule; it must contain '...'.
#  SpecMap:     Optional list of spec kinds recorded in a spec depot.
";

pub const USER: &str = "# A ForceCraft User Specification.
#
#  User:        User name.
#  Type:        service, operator or standard. The default is standard and the
#               field is read-only.
#  Email:       Address used for review mail.
#  Update:      Time this form was last written.
#  Access:      Time the user was last active. Read-only.
#  FullName:    Display name.
#  JobView:     Job filter used when a changelist is created.
#  Password:    Optional password; the client must present the same value.
#  AuthMethod:  Authentication mode: 'perforce' for a local password, 'ldap'
#               for directory authentication. The '+2fa' suffix requires a
#               second factor (for example 'perforce+2fa').
#  Reviews:     Depot files this user reviews.
";

pub const GROUP: &str = "# A ForceCraft Group Specification.
#
#  Group:       Group name.
#  Description: Free-form note for this group.
#  MaxResults:  Cap on rows a single operation may return (unless unlimited
#               or unset).
#  MaxScanRows: Cap on rows scanned from one table (unless unlimited or
#               unset).
#  MaxLockTime: Cap in milliseconds on table lock time (unless unlimited or
#               unset).
#  MaxOpenFiles:
#               Cap on files one operation may open (unless unlimited or
#               unset).
#  MaxMemory:   Cap in megabytes on memory one command may use (unless
#               unlimited or unset).
#  Timeout:     Lifetime in seconds of a login ticket (unless unlimited or
#               unset); the default is 12 hours.
#  IdleTimeout: Idle seconds before a login session expires (unless unlimited
#               or unset).
#  PasswordTimeout:
#               Lifetime in seconds of a password (unless unlimited or unset).
#  LdapConfig:  LDAP configuration used to fill the member list.
#  LdapSearchQuery:
#               LDAP query that selects group members.
#  LdapUserAttribute:
#               LDAP attribute holding a user name.
#  LdapUserDNAttribute:
#               LDAP attribute on the group object holding the user DN.
#  Subgroups:   Groups included automatically in this group.
#  Owners:      Users allowed to change this group without super access.
#  Users:       Member list, one user per line.
";

/// Install the maintained header block ahead of a generated form and normalize
/// the form whitespace. Returns `None` for forms that are not one of the mapped
/// standard specs.
pub fn canonicalize(data: &str) -> Option<String> {
    let (block, kind) = if data.starts_with("# A ForceCraft Client Specification.") {
        (CLIENT, "client")
    } else if data.starts_with("# A ForceCraft Label Specification.") {
        (LABEL, "label")
    } else if data.starts_with("# A ForceCraft Branch Specification.") {
        (BRANCH, "branch")
    } else if data.starts_with("# A ForceCraft Job Specification.") {
        (JOB, "job")
    } else if data.starts_with("# A ForceCraft Depot Specification.") {
        (DEPOT, "depot")
    } else if data.starts_with("# A ForceCraft User Specification.") {
        (USER, "user")
    } else if data.starts_with("# A ForceCraft Group Specification.") {
        (GROUP, "group")
    } else {
        return None;
    };

    // Drop the old comment header: leading lines that begin with '#' (plus any
    // blank lines). Keep the first content line even when the template has no
    // blank line between the header and the first field.
    let mut rest = String::new();
    let mut started = false;
    for line in data.lines() {
        if !started {
            let trimmed = line.trim_start();
            if trimmed.starts_with('#') || trimmed.is_empty() {
                continue;
            }
            started = true;
        }
        rest.push_str(line);
        rest.push('\n');
    }
    let rest = rest.trim_end_matches('\n');
    let mut out = String::with_capacity(block.len() + rest.len() + 2);
    out.push_str(block);
    out.push('\n');
    out.push_str(rest);

    // The form data ends with a single newline; the client renders the
    // separating blank line after the last field.
    while out.ends_with("\n\n") {
        out.pop();
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    if kind == "group" {
        // The group form separates every field by one blank line, including
        // the three list fields at the end, and does not emit a tab-only line
        // for an empty description.
        out = out.replace("\nOwners:\n", "\n\nOwners:\n");
        out = out.replace("\nUsers:\n", "\n\nUsers:\n");
        out = out.replace("Description:\n\t\n", "Description:\n\n");
        while out.contains("\n\n\n") {
            out = out.replace("\n\n\n", "\n\n");
        }
    }
    Some(out)
}

/// Lay out stored spec fields with the blank-line rule: one empty line between
/// fields, continuation lines keep their leading tabs, and no extra blank line
/// at the end.
pub fn normalize_fields(data: &str) -> String {
    let mut out = String::new();
    let mut pending_field = false;
    // Blank lines inside a description belong to it.
    let (mut text, mut blank) = (false, 0);
    for raw in data.lines() {
        let line = raw.trim_end();
        if line.trim().is_empty() {
            blank += 1;
            continue;
        }
        let is_field = !line.starts_with('\t') && !line.starts_with(' ');
        if text && !is_field && !out.ends_with("Description:\n") {
            out.push_str(&"\t\n".repeat(blank));
        }
        blank = 0;
        text = if is_field { line.starts_with("Description:") } else { text };
        if is_field {
            if pending_field && !out.ends_with("\n\n") {
                out.push('\n');
            }
            out.push_str(line);
            out.push('\n');
            pending_field = true;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    while out.ends_with("\n\n") {
        out.pop();
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_client_header_and_keeps_fields() {
        let form = "# A ForceCraft Client Specification.\n#\n\nClient:\tws\n\nOwner:\tme\n";
        let out = canonicalize(form).unwrap();
        assert!(out.starts_with("# A ForceCraft Client Specification.\n"));
        assert!(out.contains("\n\nClient:\tws\n\nOwner:\tme\n"));
    }

    #[test]
    fn headers_are_original_prose() {
        for block in [CLIENT, LABEL, BRANCH, JOB, DEPOT, USER, GROUP] {
            assert!(!block.contains("Perforce"), "vendor name in header");
            assert!(!block.contains("p4 help"), "vendor help reference");
        }
    }

    #[test]
    fn a_description_keeps_its_blank_lines() {
        let form = "Client:\tc\nDescription:\n\n\tone\n\t\n\n\t  two\n\n\nView:\n\t//a\n\n\t//b\n";
        let want = "Client:\tc\n\nDescription:\n\tone\n\t\n\t\n\t  two\n\nView:\n\t//a\n\t//b\n";
        assert_eq!(normalize_fields(form), want);
    }

    #[test]
    fn job_has_no_trailing_blank_line() {
        let form = "# A ForceCraft Job Specification.\n#\n\nJob:\tjob000001\n\nDescription:\n\t\n\n";
        let out = canonicalize(form).unwrap();
        assert!(out.ends_with("\t\n"));
    }

    #[test]
    fn group_separates_final_list_fields() {
        let form = "# A ForceCraft Group Specification.\n#\n\nSubgroups:\n\nOwners:\n\nUsers:\n";
        let out = canonicalize(form).unwrap();
        assert!(out.contains("\n\nOwners:\n"));
        assert!(out.contains("\n\nUsers:\n"));
    }

    #[test]
    fn other_specs_are_untouched() {
        assert!(canonicalize("# A ForceCraft Stream Specification.\n").is_none());
    }
}
