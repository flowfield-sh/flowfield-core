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
PRAGMA user_version=3;
