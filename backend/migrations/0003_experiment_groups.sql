CREATE TABLE IF NOT EXISTS experiment_groups (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    dataset_id TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS group_workspaces (
    group_id TEXT PRIMARY KEY REFERENCES experiment_groups(id),
    revision INTEGER NOT NULL DEFAULT 0,
    draft TEXT NOT NULL CHECK(json_valid(draft)),
    settings TEXT NOT NULL CHECK(json_valid(settings)),
    updated_at TEXT NOT NULL
);
-- Ownership is separate from immutable resource bodies and their hashes.
CREATE TABLE IF NOT EXISTS group_resources (
    kind TEXT NOT NULL,
    resource_id TEXT NOT NULL,
    group_id TEXT NOT NULL REFERENCES experiment_groups(id),
    access TEXT NOT NULL CHECK(access IN ('owned','historical')),
    PRIMARY KEY(kind,resource_id,group_id)
);
CREATE UNIQUE INDEX IF NOT EXISTS resource_single_owner ON group_resources(kind,resource_id) WHERE access='owned';
CREATE TABLE IF NOT EXISTS group_migrations (
    id TEXT PRIMARY KEY,
    report TEXT NOT NULL CHECK(json_valid(report)),
    created_at TEXT NOT NULL
);
