CREATE TABLE projects (
    project TEXT PRIMARY KEY
) WITHOUT ROWID;
CREATE TABLE runs (
    project TEXT NOT NULL REFERENCES projects, id TEXT NOT NULL,
    created INTEGER NOT NULL, ended INTEGER, state TEXT NOT NULL,
    actor TEXT NOT NULL, source TEXT NOT NULL, snapshot TEXT NOT NULL,
    parent TEXT, recipe_hash TEXT, policy TEXT, budget TEXT,
    input TEXT, plan TEXT NOT NULL,
    PRIMARY KEY(project,id)
) WITHOUT ROWID;
CREATE INDEX recent ON runs(created DESC,id,project);
CREATE INDEX project_history ON runs(project,created DESC,id);
CREATE INDEX active_runs ON runs(project,created DESC,id) WHERE state IN ('queued','running');
CREATE INDEX retention ON runs(project,ended) WHERE ended IS NOT NULL;
CREATE INDEX inbox ON runs(state,created DESC,id);

-- Definitions retain the recipe format. Results are absent until a step starts.
CREATE TABLE steps (
    project TEXT NOT NULL, id TEXT NOT NULL, step TEXT NOT NULL,
    ordinal INTEGER NOT NULL, definition TEXT NOT NULL, outcome TEXT,
    state TEXT GENERATED ALWAYS AS (coalesce(json_extract(outcome,'$.state'),'pending')) STORED,
    PRIMARY KEY(project,id,step), UNIQUE(project,id,ordinal),
    FOREIGN KEY(project,id) REFERENCES runs ON DELETE CASCADE
) WITHOUT ROWID;
CREATE TABLE artifacts (
    project TEXT NOT NULL, id TEXT NOT NULL, step TEXT NOT NULL, path TEXT NOT NULL,
    hash TEXT NOT NULL, bytes INTEGER NOT NULL,
    PRIMARY KEY(project,id,step,path),
    FOREIGN KEY(project,id,step) REFERENCES steps ON DELETE CASCADE
) WITHOUT ROWID;
CREATE TABLE events (
    project TEXT NOT NULL, id TEXT NOT NULL, ordinal INTEGER NOT NULL,
    step TEXT, at_ms INTEGER NOT NULL, actor TEXT NOT NULL, state TEXT NOT NULL,
    PRIMARY KEY(project,id,ordinal),
    FOREIGN KEY(project,id) REFERENCES runs ON DELETE CASCADE,
    FOREIGN KEY(project,id,step) REFERENCES steps ON DELETE CASCADE
) WITHOUT ROWID;
CREATE TABLE decisions (
    project TEXT NOT NULL, id TEXT NOT NULL, ordinal INTEGER NOT NULL,
    step TEXT NOT NULL, at_ms INTEGER NOT NULL, actor TEXT NOT NULL, verdict TEXT NOT NULL, reason TEXT NOT NULL,
    PRIMARY KEY(project,id,ordinal),
    FOREIGN KEY(project,id,step) REFERENCES steps ON DELETE CASCADE
) WITHOUT ROWID;
CREATE TABLE streams (
    project TEXT NOT NULL, name TEXT NOT NULL, id TEXT NOT NULL,
    PRIMARY KEY(project,name,id),
    FOREIGN KEY(project,id) REFERENCES runs ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX memberships ON streams(project,id,name);
CREATE TABLE requests (
    project TEXT NOT NULL, request TEXT NOT NULL, id TEXT NOT NULL,
    PRIMARY KEY(project,request), FOREIGN KEY(project,id) REFERENCES runs
) WITHOUT ROWID;

-- Small, independently versioned controller documents, addressed by their public names.
CREATE TABLE records (
    project TEXT NOT NULL REFERENCES projects, kind TEXT NOT NULL, key TEXT NOT NULL,
    data TEXT NOT NULL CHECK(json_valid(data)), PRIMARY KEY(project,kind,key)
) WITHOUT ROWID;

-- Query projections are maintained in the same transaction as their sources.
CREATE TABLE summaries (
    project TEXT NOT NULL, id TEXT NOT NULL, search TEXT NOT NULL, summary TEXT NOT NULL,
    PRIMARY KEY(project,id), FOREIGN KEY(project,id) REFERENCES runs ON DELETE CASCADE
) WITHOUT ROWID;
CREATE TABLE attempts (
    project TEXT NOT NULL, id TEXT NOT NULL, ordinal INTEGER NOT NULL,
    tokens INTEGER, cached INTEGER, reported REAL, estimated REAL, detail TEXT NOT NULL,
    PRIMARY KEY(project,id,ordinal), FOREIGN KEY(project,id) REFERENCES runs ON DELETE CASCADE
) WITHOUT ROWID;
CREATE TABLE metadata (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;

-- One queue per project and resource. Promotion retains the ticket until the
-- step result is durable, even if the supervisor dies during execution.
CREATE TABLE resource_queue (
    ticket INTEGER PRIMARY KEY AUTOINCREMENT,
    project TEXT NOT NULL, resource TEXT NOT NULL, id TEXT NOT NULL, step TEXT NOT NULL,
    held INTEGER NOT NULL DEFAULT 0 CHECK (held IN (0,1)),
    UNIQUE (project,id,step),
    FOREIGN KEY (project,id,step) REFERENCES steps ON DELETE CASCADE
);
CREATE INDEX resource_order ON resource_queue(project,resource,ticket);
CREATE UNIQUE INDEX resource_owner ON resource_queue(project,resource) WHERE held=1;

-- Local checkout metadata stays out of serialized run records and reports.
CREATE TABLE checkouts (
    project TEXT NOT NULL, id TEXT NOT NULL, path BLOB NOT NULL,
    PRIMARY KEY (project,id),
    FOREIGN KEY (project,id) REFERENCES runs ON DELETE CASCADE
) WITHOUT ROWID;
