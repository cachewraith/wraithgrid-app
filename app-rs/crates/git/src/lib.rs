//! Git for Wraithgrid's panes (port of `src/main/git.ts` and the renderer's `diff.ts` and
//! `commit-graph.ts`): status, diff, commit, push/pull, branches, worktrees and history, a
//! clone for a new project, pull requests through `gh` (pr.rs), the Changes panel's branch diff
//! and its pull request / issues reading through `gh` (review.rs), a failed check's message for an agent (checks.rs), its review threads (threads.rs) and merge
//! (merge.rs), checkpoints to rewind a chat
//! turn (and its Last turn diff), what a new worktree is set up
//! with, races across worktrees (#168) and a team's merges (#282), comments on diff lines (comments.rs, #272), what an agent drafts a commit message from (draft.rs, #275), plus the pure parsing the Changes panel draws from. No UI here;
//! every git call is blocking, so callers run it off the UI thread.

pub mod checkpoint;
mod checks;
mod cleanup;
mod clone;
pub mod comments;
pub mod commit_graph;
pub mod diff;
pub mod draft;
mod events;
mod files;
mod folder;
mod git;
mod history;
mod merge;
mod pr;
mod race;
mod review;
mod runner;
mod setup;
mod team;
mod threads;

pub use checkpoint::{
    checkpoint_ref, delete_checkpoints, mark_turn_end, prune_checkpoints, prune_checkpoints_before,
    rewind_files, rewind_preview, snapshot, turn_diff, FileChange, RewindFile, RewindPlan,
    Snapshot, Unavailable, CHECKPOINTS_KEPT,
};
pub use checks::{
    about_pr, actions_job, failed_checks_message, fix_checks, FailedCheck, FailedLog, FixMessage,
    LOG_BUFFER, LOG_CHARS_MAX, LOG_LINES_MAX,
};
pub use cleanup::{cleanup_keep_reason, cleanup_worktree, now_ms};
pub use clone::{clone_repo, repo_dir_name, valid_clone_url, Cloned, CLONE_URL_MAX};
pub use commit_graph::{layout_graph, ref_labels, Edge, GraphCommit, GraphRow, RefKind, RefLabel};
pub use diff::{
    line_numbers, parse_patch, same_diff, DiffFile, DiffLine, DiffLineKind, DiffStatus, LineNos,
};
pub use events::{
    failed_check_text, has_write, poll_checks, poll_issues, poll_labelled, poll_pulls,
    repo_of_folder, Polled, RepoEvent,
};
pub use files::{commit_files, discard_file, parse_name_status, GitChange};
pub use folder::{
    folder_facts, FolderCommit, FolderFacts, FolderFile, FolderRepo, FOLDER_REPOS_MAX,
};
pub use git::*;
pub use history::{git_log, git_show, parse_log, GitCommit, GitLog, GitShow, LOG_PAGE};
pub use merge::{
    can_merge_later, merge_block, merge_question, pr_step, pr_work, MergeAsk, MergeFacts,
    MergeMethod, PrStep, PrWork,
};
pub use pr::{
    create_pull_request, default_base, gh_cli, parse_pr_url, parse_remote_branches, pr_body,
    pr_create_args, pr_draft, pr_text_problem, remote_host, GhState, PrCreated, PrDraft, PrRequest,
    PR_BODY_MAX, PR_COMMITS_MAX, PR_TITLE_MAX,
};
pub use race::{
    compare_trees, discard_runner, head_commit, keep_runner, parse_numstat, snapshot_tree,
    DiffStat, KeepHow, RaceDiff,
};
pub use review::{
    branch_diff, github_repo, issue_list, issue_set_closed, issue_view, issue_view_in, parse_check,
    parse_issue_list, parse_issue_view, parse_pr_view, pr_view, safe_url, CheckState, GhComment,
    IssueList, IssueRow, IssueView, PrCheck, PrLookup, PrReview, PrState, PrView, SourceDiff,
    GH_BODY_MAX, GH_COMMENT_MAX, GH_ROWS_MAX, GH_TITLE_MAX, ISSUES_LIMIT,
};
pub use runner::{GitCli, GitError, GitRunner};
pub use setup::{
    copy_setup_files, glob_match, suggest_setup_command, top_level_names, valid_copy_pattern,
    SETUP_FILES_MAX, SETUP_FILE_BYTES_MAX,
};
pub use team::{merge_team_branch, team_work, TeamWork};
pub use threads::{
    reply_to_thread, resolve_thread, thread_place, threads_by_file, threads_message, ReviewThread,
    ThreadComment, REPLY_MAX,
};
