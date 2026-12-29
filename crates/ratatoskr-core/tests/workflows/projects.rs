use super::*;

#[test]
fn project_monitor_counts_only_skill_changes_and_surfaces_missing_upstream() {
    let f = Fixture::new();
    let project = f.root.join("project");
    fs::create_dir_all(project.join("agent-skills")).unwrap();
    git(&project, &["init", "-b", "main"]);
    fs::write(project.join("agent-skills/SKILL.md"), "Skill source").unwrap();
    fs::write(project.join("unrelated.txt"), "Not a skill").unwrap();
    let config = f.root.join("config.toml");
    save(&config, &f.settings).unwrap();
    let status = add_project(&config, &project, "agent-skills").unwrap();
    assert_eq!(status.changed_files, 2); // Source plus project marker, not unrelated.txt.
    assert!(status.upstream.is_none());
    assert!(status.outgoing_commits.is_none());
    assert_eq!(load(&config).unwrap().projects, vec![project.clone()]);
    fs::remove_file(project.join(".ratatoskr.toml")).unwrap();
    assert!(project_status(&project).error.is_some());
}

#[test]
fn project_monitor_detects_only_unpushed_skill_commits() {
    let f = Fixture::new();
    let remote = f.root.join("remote");
    fs::create_dir(&remote).unwrap();
    git(&remote, &["init", "--bare", "-b", "main"]);
    let project = f.root.join("project");
    fs::create_dir_all(project.join("agent-skills")).unwrap();
    git(&project, &["init", "-b", "main"]);
    git(&project, &["config", "user.name", "Ratatoskr tests"]);
    git(&project, &["config", "user.email", "tests@localhost"]);
    git(&project, &["config", "commit.gpgsign", "false"]);
    fs::write(project.join("agent-skills/SKILL.md"), "Initial").unwrap();
    fs::write(project.join(".ratatoskr.toml"), "source='agent-skills'\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-m", "Initial"]);
    let remote_url = remote
        .to_str()
        .unwrap()
        .trim_start_matches("\\\\?\\")
        .replace('\\', "/");
    git(&project, &["remote", "add", "origin", &remote_url]);
    git(&project, &["push", "-u", "origin", "main"]);
    fs::write(project.join("unrelated.txt"), "Change").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-m", "Unrelated"]);
    assert_eq!(project_status(&project).outgoing_commits, Some(0));
    fs::write(project.join("agent-skills/SKILL.md"), "Changed").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-m", "Skills"]);
    assert_eq!(project_status(&project).outgoing_commits, Some(1));
}

#[test]
fn project_source_lookup_accepts_native_and_simplified_canonical_paths() {
    let f = Fixture::new();
    let project = f.root.join("project");
    fs::create_dir_all(project.join("agent-skills/skills")).unwrap();
    git(&project, &["init", "-b", "main"]);
    let config = f.root.join("config.toml");
    save(&config, &f.settings).unwrap();
    add_project(&config, &project, "agent-skills").unwrap();
    let settings = load(&config).unwrap();
    let native = project.canonicalize().unwrap();
    let simplified = dunce::canonicalize(&project).unwrap();
    assert_eq!(settings.projects, vec![native.clone()]);
    let markdown = ratatoskr_core::new_skill_markdown("project-review", "Review project").unwrap();
    ratatoskr_core::create_skill(&settings, Some(&simplified), "project-review", &markdown)
        .unwrap();
    for root in [&native, &simplified] {
        let skill = ratatoskr_core::read_skill(&settings, Some(root), "project-review").unwrap();
        assert_eq!(skill.markdown, markdown);
    }
    let unregistered = f.root.join("unregistered");
    fs::create_dir(&unregistered).unwrap();
    let error = ratatoskr_core::read_skill(&settings, Some(&unregistered), "project-review")
        .err()
        .unwrap();
    assert!(
        error.to_string().contains("Project is not registered"),
        "{error:#}"
    );
}

#[cfg(windows)]
#[test]
fn windows_project_lookup_and_removal_accept_equivalent_path_spellings() {
    let f = Fixture::new();
    let project = f.root.join("project");
    fs::create_dir_all(project.join("agent-skills/skills")).unwrap();
    git(&project, &["init", "-b", "main"]);
    let config = f.root.join("config.toml");
    save(&config, &f.settings).unwrap();
    add_project(&config, &project, "agent-skills").unwrap();
    let settings = load(&config).unwrap();
    let native = project.canonicalize().unwrap();
    assert!(native.to_str().unwrap().starts_with("\\\\?\\"));
    assert_eq!(settings.projects, vec![native.clone()]);
    let markdown = ratatoskr_core::new_skill_markdown("project-review", "Review project").unwrap();
    ratatoskr_core::create_skill(&settings, Some(&native), "project-review", &markdown).unwrap();
    let plain = dunce::canonicalize(&project).unwrap();
    let plain = plain.to_str().unwrap();
    let flipped_drive = {
        let (drive, rest) = plain.split_at(1);
        let drive = if drive == drive.to_uppercase() {
            drive.to_lowercase()
        } else {
            drive.to_uppercase()
        };
        format!("{drive}{rest}")
    };
    let spellings = [
        native.to_str().unwrap().to_owned(),
        plain.to_owned(),
        format!("{plain}\\"),
        flipped_drive.clone(),
        plain.replace('\\', "/"),
        format!("{}/", flipped_drive.replace('\\', "/")),
    ];
    for spelling in &spellings {
        let root = PathBuf::from(spelling);
        let skill = ratatoskr_core::read_skill(&settings, Some(&root), "project-review")
            .unwrap_or_else(|error| panic!("{spelling}: {error:#}"));
        assert_eq!(skill.markdown, markdown);
        ratatoskr_core::preview_skill(
            &settings,
            Some(&root),
            "project-review",
            &skill.markdown,
            &skill.metadata,
            "test",
            "codex",
        )
        .unwrap_or_else(|error| panic!("{spelling}: {error:#}"));
    }
    apply(&settings).unwrap();
    assert_eq!(owned_project_roots(&settings), 1);
    let removal = PathBuf::from(spellings.last().unwrap());
    ratatoskr_core::remove_project(&config, &removal).unwrap();
    assert!(load(&config).unwrap().projects.is_empty());
    assert_eq!(owned_project_roots(&settings), 0);
}

fn owned_project_roots(settings: &Settings) -> usize {
    let manifest = settings
        .state_dir
        .join(&settings.machine)
        .join("manifest.json");
    let value: serde_json::Value = serde_json::from_slice(&fs::read(manifest).unwrap()).unwrap();
    value["project_roots"].as_object().unwrap().len()
}

#[test]
fn refused_project_registration_leaves_the_project_and_settings_untouched() {
    let f = Fixture::new();
    let project = f.root.join("project");
    let nested = project.join("packages/app");
    for root in [&project, &nested] {
        fs::create_dir_all(root.join("agent-skills/skills")).unwrap();
    }
    git(&project, &["init", "-b", "main"]);
    let config = f.root.join("config.toml");
    save(&config, &f.settings).unwrap();
    let saved = fs::read(&config).unwrap();
    let refuse = |root: &Path, source: &str, reason: &str| {
        let error = format!("{:#}", add_project(&config, root, source).err().unwrap());
        assert!(error.contains(reason), "{error}");
        assert_eq!(fs::read(&config).unwrap(), saved);
    };
    refuse(&nested, "agent-skills", "Register the Git repository root");
    assert!(!nested.join(".ratatoskr.toml").exists());
    refuse(&project, "missing", "source directory does not exist");
    let marker = project.join(".ratatoskr.toml");
    assert!(!marker.exists());
    // Another machine may already have registered this project with a different folder.
    fs::write(&marker, "source='other'\n").unwrap();
    refuse(&project, "agent-skills", "points to another source");
    assert_eq!(fs::read_to_string(&marker).unwrap(), "source='other'\n");
}

#[test]
fn project_removal_refuses_unregistered_roots_and_accepts_deleted_registered_roots() {
    let f = Fixture::new();
    let project = f.root.join("project");
    fs::create_dir_all(project.join("agent-skills/skills")).unwrap();
    git(&project, &["init", "-b", "main"]);
    let config = f.root.join("config.toml");
    save(&config, &f.settings).unwrap();
    add_project(&config, &project, "agent-skills").unwrap();
    let settings = load(&config).unwrap();
    let registered = settings.projects.clone();
    let markdown = ratatoskr_core::new_skill_markdown("project-review", "Review project").unwrap();
    ratatoskr_core::create_skill(&settings, Some(&project), "project-review", &markdown).unwrap();
    apply(&settings).unwrap();
    assert_eq!(owned_project_roots(&settings), 1);
    let unregistered = f.root.join("unregistered");
    fs::create_dir(&unregistered).unwrap();
    let error = ratatoskr_core::remove_project(&config, &unregistered)
        .err()
        .unwrap();
    assert!(
        error.to_string().contains("Project is not registered"),
        "{error:#}"
    );
    assert_eq!(load(&config).unwrap().projects, registered);
    fs::remove_dir_all(&project).unwrap();
    ratatoskr_core::remove_project(&config, &registered[0]).unwrap();
    assert!(load(&config).unwrap().projects.is_empty());
    assert_eq!(owned_project_roots(&settings), 0);
}

#[test]
fn project_content_renders_with_shared_machine_settings_and_can_be_detached() {
    let f = Fixture::new();
    let project = f.root.join("project");
    fs::create_dir_all(project.join("agent-skills/skills/project-review")).unwrap();
    git(&project, &["init", "-b", "main"]);
    fs::write(
        project.join("agent-skills/skills/project-review/skill.toml"),
        "",
    )
    .unwrap();
    fs::write(
        project.join("agent-skills/skills/project-review/SKILL.md"),
        "---\nname: project-review\ndescription: Review this project\n---\nUse {{af:machine}}.\n",
    )
    .unwrap();
    let config = f.root.join("config.toml");
    save(&config, &f.settings).unwrap();
    add_project(&config, &project, "agent-skills").unwrap();
    let settings = load(&config).unwrap();
    let initial = plan(&settings).unwrap();
    assert_eq!(initial.skills, 2);
    let output = initial
        .changes
        .iter()
        .find(|c| c.path.ends_with("project-review/SKILL.md"))
        .unwrap()
        .path
        .clone();
    apply(&settings).unwrap();
    assert!(fs::read_to_string(&output).unwrap().contains("Use test."));
    let skills = output.parent().unwrap().parent().unwrap();
    assert_eq!(
        f.ownership()["target_harnesses"][skills.to_str().unwrap()],
        "codex"
    );
    ratatoskr_core::remove_project(&config, &project).unwrap();
    assert!(output.is_file(), "Detaching preserves project output");
    assert!(
        f.ownership()["target_harnesses"]
            .get(skills.to_str().unwrap())
            .is_none()
    );
    assert!(
        f.ownership()["target_harnesses"]
            .as_object()
            .unwrap()
            .keys()
            .all(|path| !Path::new(path).starts_with(skills.parent().unwrap()))
    );
    assert!(plan(&load(&config).unwrap()).unwrap().conflicts.is_empty());
}

#[test]
fn a_directory_whose_git_points_at_another_worktree_is_not_a_checkout_root() {
    let f = Fixture::new();
    let elsewhere = f.root.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let repository = f.root.join("repository");
    fs::create_dir_all(&repository).unwrap();
    git(&repository, &["init", "-b", "main"]);
    git(
        &repository,
        &["config", "core.worktree", &git_path(&elsewhere)],
    );
    let project = f.root.join("project");
    fs::create_dir_all(project.join("agent-skills/skills")).unwrap();
    fs::write(project.join(".ratatoskr.toml"), "source = 'agent-skills'\n").unwrap();
    fs::write(
        project.join(".git"),
        format!("gitdir: {}\n", git_path(&repository.join(".git"))),
    )
    .unwrap();
    let error = project_status(&project).error.unwrap();
    assert!(
        error.contains("Register the Git repository root"),
        "{error}"
    );
}

#[test]
fn project_harness_selection_avoids_shared_roots_and_filters_editor_targets() {
    let mut f = Fixture::new();
    f.presets(&["codex", "antigravity"], "live");
    let project = f.register_skill_project();
    let profile = fs::read_to_string(f.settings.source.join("machines/test.toml")).unwrap();
    assert!(
        plan(&f.settings)
            .unwrap_err()
            .to_string()
            .contains("Harness output roots overlap")
    );
    f.write(
        "machines/test.toml",
        &format!("project_harnesses=['codex']\n{profile}"),
    );
    let report = plan(&f.settings).unwrap();
    assert_eq!(report.skills, 3);
    assert_eq!(
        report
            .changes
            .iter()
            .filter(|change| change.path.starts_with(&project))
            .count(),
        1
    );
    apply(&f.settings).unwrap();
    let output = project.join(".agents/skills/project-review/SKILL.md");
    assert!(output.is_file());
    for path in [
        ".agents/skills/review-code/SKILL.md",
        ".codex/AGENTS.md",
        ".gemini/config/skills/review-code/SKILL.md",
        ".gemini/config/AGENTS.md",
    ] {
        assert!(f.root.join("home").join(path).is_file(), "{path}");
    }
    let statuses = ratatoskr_core::skill_target_statuses(&f.settings).unwrap();
    let project_key = format!("{}:project-review", project.display());
    assert_eq!(
        statuses[&project_key],
        std::collections::BTreeMap::from([("codex".into(), true)])
    );
    assert!(statuses[":review-code"]["antigravity"]);
    let targets = ratatoskr_core::preview_targets(&f.settings).unwrap();
    assert!(
        targets
            .iter()
            .find(|target| target.harness == "codex")
            .unwrap()
            .project_enabled
    );
    assert!(
        !targets
            .iter()
            .find(|target| target.harness == "antigravity")
            .unwrap()
            .project_enabled
    );
    let document =
        ratatoskr_core::read_skill(&f.settings, Some(&project), "project-review").unwrap();
    for harness in ["codex", "antigravity"] {
        let preview = ratatoskr_core::preview_skill(
            &f.settings,
            Some(&project),
            "project-review",
            &document.markdown,
            &document.metadata,
            "test",
            harness,
        );
        let path = ratatoskr_core::preview_install_path(
            &f.settings,
            Some(&project),
            "project-review",
            "test",
            harness,
        );
        if harness == "codex" {
            assert_eq!(preview.unwrap().len(), 1);
            assert_eq!(path.unwrap().join("SKILL.md"), output);
        } else {
            assert!(preview.is_err());
            assert!(path.is_err());
        }
    }
    assert!(
        ratatoskr_core::preview_skill(
            &f.settings,
            None,
            "review-code",
            &document.markdown.replace("project-review", "review-code"),
            "",
            "test",
            "antigravity"
        )
        .is_ok()
    );
}

#[test]
fn empty_project_harnesses_preserve_outputs_until_former_target_review() {
    let mut f = Fixture::new();
    f.presets(&["codex", "antigravity"], "live");
    let project = f.register_skill_project();
    let profile = fs::read_to_string(f.settings.source.join("machines/test.toml")).unwrap();
    f.write(
        "machines/test.toml",
        &format!("project_harnesses=['codex']\n{profile}"),
    );
    apply(&f.settings).unwrap();
    let output = project.join(".agents/skills/project-review/SKILL.md");
    let owned = f.ownership();
    f.write(
        "machines/test.toml",
        &format!("project_harnesses=[]\n{profile}"),
    );
    let report = plan(&f.settings).unwrap();
    assert_eq!(report.skills, 2);
    assert_eq!(report.stale_targets.len(), 1);
    assert!(report.stale_targets[0].path.starts_with(&project));
    assert!(apply(&f.settings).is_err());
    assert!(output.is_file());
    assert_eq!(f.ownership(), owned);
    let preview = ratatoskr_core::preview_stale_target(
        &f.settings,
        &report.stale_targets[0].path,
        ratatoskr_core::StaleAction::Forget,
    )
    .unwrap();
    ratatoskr_core::resolve_stale_target(&f.settings, &serde_json::to_string(&preview).unwrap())
        .unwrap();
    apply(&f.settings).unwrap();
    assert!(
        output.is_file(),
        "Keeping a former target must preserve its installed copy"
    );
    assert!(
        f.ownership()["files"]
            .get(output.to_str().unwrap())
            .is_none()
    );
    assert!(plan(&f.settings).unwrap().stale_targets.is_empty());
}

#[test]
fn staging_project_targets_and_draft_validation_use_only_project_harnesses() {
    let mut f = Fixture::new();
    f.presets(&["codex", "antigravity"], "staging");
    let project = f.register_skill_project();
    let profile = fs::read_to_string(f.settings.source.join("machines/test.toml")).unwrap();
    f.write(
        "machines/test.toml",
        &format!("project_harnesses=['codex']\n{profile}"),
    );
    let report = plan(&f.settings).unwrap();
    assert_eq!(report.skills, 3);
    let output = ratatoskr_core::preview_install_path(
        &f.settings,
        Some(&project),
        "project-review",
        "test",
        "codex",
    )
    .unwrap();
    assert!(
        report
            .changes
            .iter()
            .any(|change| change.path == output.join("SKILL.md"))
    );
    assert!(output.starts_with(&f.settings.state_dir));
    let document =
        ratatoskr_core::read_skill(&f.settings, Some(&project), "project-review").unwrap();
    let draft = format!(
        "{}\n<!-- only harness=antigravity -->{{{{af:missing}}}}<!-- /only -->\n",
        document.markdown
    );
    let analysis = ratatoskr_core::analyze_skill(
        &f.settings,
        Some(&project),
        "project-review",
        &draft,
        "test",
        "codex",
    )
    .unwrap();
    assert!(
        !analysis.blocks[0].reachable,
        "Excluded project harnesses cannot make a condition reachable"
    );
    assert!(
        ratatoskr_core::analyze_skill(
            &f.settings,
            Some(&project),
            "project-review",
            &draft,
            "test",
            "antigravity"
        )
        .is_err()
    );
    ratatoskr_core::save_skill_draft(
        &f.settings,
        Some(&project),
        "project-review",
        &draft,
        &document.metadata,
        &document.markdown_hash,
        &document.metadata_hash,
    )
    .unwrap();
    apply(&f.settings).unwrap();
    assert!(output.join("SKILL.md").is_file());
    assert!(!project.join(".agents").exists());
}
