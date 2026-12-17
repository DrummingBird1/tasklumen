-- Version 1 of the file. It never changes any more, because files out there were made with it. A
-- change becomes a step of its own, in a file named after the version to which it leads.
--
-- All times are in seconds since 1970, UTC. NULL is a value that could not be measured.

-- created, app_version, clean_exit (0 while the program runs), last_check, retention_days, and for
-- the check of the clock: clock_ok, clock_ahead, clock_behind.
CREATE TABLE meta (
  k TEXT PRIMARY KEY,
  v ANY
) STRICT, WITHOUT ROWID;

-- A time of recording without an interruption. What lies between two of them is a gap.
--   missing: the names of the signals that could not be read.
--   began: why it did not go on from the one before. 0: the program started, 1: the PC woke up,
--     2: the user had paused the history, 3: the clock was set.
--   os_start: the last start of Windows before it.
--   quit: 1 if the user ended the program afterwards.
CREATE TABLE session (
  id       INTEGER PRIMARY KEY,
  t_start  INTEGER NOT NULL,
  t_end    INTEGER,
  os_build INTEGER NOT NULL,
  ram_mib  INTEGER NOT NULL,
  cpus     INTEGER NOT NULL,
  missing  TEXT    NOT NULL DEFAULT '[]' CHECK (json_valid(missing)),
  began    INTEGER NOT NULL DEFAULT 0,
  os_start INTEGER,
  quit     INTEGER NOT NULL DEFAULT 0
) STRICT;

-- The only table with names. The key never is a path.
--   last_seen: the number of the day since 1970.
CREATE TABLE app (
  id        INTEGER PRIMARY KEY,
  key       TEXT    NOT NULL UNIQUE,
  name      TEXT    NOT NULL,
  publisher TEXT,
  kind      INTEGER NOT NULL,
  last_seen INTEGER NOT NULL
) STRICT;

-- All apps that have no row of their own in a bucket.
INSERT INTO app VALUES (0, 'exe:?/*', '', NULL, 4, 0);

-- The last hour, second by second. Each minute takes the place of the one an hour before.
--   slot: the number of the minute, modulo 60.
--   t: when the minute begins.
--   fmt: how data is packed.
CREATE TABLE sys_1s (
  slot INTEGER PRIMARY KEY,
  t    INTEGER NOT NULL,
  fmt  INTEGER NOT NULL,
  data BLOB    NOT NULL
) STRICT;

-- The whole PC. t is the beginning of the bucket, and cov says for how many of its seconds something
-- was measured. Shares are in hundredths of a percent, latencies in microseconds, sizes in MiB, data
-- in KiB per second.
CREATE TABLE sys_10s (
  t             INTEGER PRIMARY KEY,
  cov           INTEGER NOT NULL CHECK (cov > 0),
  cpu           INTEGER,
  cpu_max       INTEGER,
  cpu_low       INTEGER,
  cpu_dpc       INTEGER,
  cpu_limit     INTEGER,
  mem_avail     INTEGER,
  commit_mb     INTEGER,
  commit_lim    INTEGER,
  paging        INTEGER,
  paging_max    INTEGER,
  disk_busy     INTEGER,
  disk_busy_max INTEGER,
  disk_us       INTEGER,
  disk_us_max   INTEGER,
  disk_ops      INTEGER,
  disk_strain   INTEGER,
  disk_r        INTEGER,
  disk_w        INTEGER,
  gpu           INTEGER,
  gpu_max       INTEGER,
  gpu_mem       INTEGER,
  net_rx        INTEGER,
  net_tx        INTEGER,
  net_retx      INTEGER,
  power         INTEGER,
  missed        INTEGER
) STRICT;

CREATE TABLE sys_1m (
  t             INTEGER PRIMARY KEY,
  cov           INTEGER NOT NULL CHECK (cov > 0),
  cpu           INTEGER,
  cpu_max       INTEGER,
  cpu_low       INTEGER,
  cpu_dpc       INTEGER,
  cpu_limit     INTEGER,
  mem_avail     INTEGER,
  commit_mb     INTEGER,
  commit_lim    INTEGER,
  paging        INTEGER,
  paging_max    INTEGER,
  disk_busy     INTEGER,
  disk_busy_max INTEGER,
  disk_us       INTEGER,
  disk_us_max   INTEGER,
  disk_ops      INTEGER,
  disk_strain   INTEGER,
  disk_r        INTEGER,
  disk_w        INTEGER,
  gpu           INTEGER,
  gpu_max       INTEGER,
  gpu_mem       INTEGER,
  net_rx        INTEGER,
  net_tx        INTEGER,
  net_retx      INTEGER,
  power         INTEGER,
  missed        INTEGER
) STRICT;

CREATE TABLE sys_5m (
  t             INTEGER PRIMARY KEY,
  cov           INTEGER NOT NULL CHECK (cov > 0),
  cpu           INTEGER,
  cpu_max       INTEGER,
  cpu_low       INTEGER,
  cpu_dpc       INTEGER,
  cpu_limit     INTEGER,
  mem_avail     INTEGER,
  commit_mb     INTEGER,
  commit_lim    INTEGER,
  paging        INTEGER,
  paging_max    INTEGER,
  disk_busy     INTEGER,
  disk_busy_max INTEGER,
  disk_us       INTEGER,
  disk_us_max   INTEGER,
  disk_ops      INTEGER,
  disk_strain   INTEGER,
  disk_r        INTEGER,
  disk_w        INTEGER,
  gpu           INTEGER,
  gpu_max       INTEGER,
  gpu_mem       INTEGER,
  net_rx        INTEGER,
  net_tx        INTEGER,
  net_retx      INTEGER,
  power         INTEGER,
  missed        INTEGER
) STRICT;

-- The apps that used the most in a bucket, and the sum of all others as app 0.
CREATE TABLE app_10s (
  t       INTEGER NOT NULL,
  app_id  INTEGER NOT NULL REFERENCES app(id),
  cov     INTEGER NOT NULL CHECK (cov > 0),
  cpu     INTEGER,
  cpu_max INTEGER,
  mem     INTEGER,
  io      INTEGER,
  gpu     INTEGER,
  net     INTEGER,
  PRIMARY KEY (t, app_id)
) STRICT, WITHOUT ROWID;

CREATE TABLE app_1m (
  t       INTEGER NOT NULL,
  app_id  INTEGER NOT NULL REFERENCES app(id),
  cov     INTEGER NOT NULL CHECK (cov > 0),
  cpu     INTEGER,
  cpu_max INTEGER,
  mem     INTEGER,
  io      INTEGER,
  gpu     INTEGER,
  net     INTEGER,
  PRIMARY KEY (t, app_id)
) STRICT, WITHOUT ROWID;

CREATE TABLE app_5m (
  t       INTEGER NOT NULL,
  app_id  INTEGER NOT NULL REFERENCES app(id),
  cov     INTEGER NOT NULL CHECK (cov > 0),
  cpu     INTEGER,
  cpu_max INTEGER,
  mem     INTEGER,
  io      INTEGER,
  gpu     INTEGER,
  net     INTEGER,
  PRIMARY KEY (t, app_id)
) STRICT, WITHOUT ROWID;

-- What every app used on each day since 1970, not only those that used the most. The network has
-- seconds of its own, because only the optional service can measure it.
CREATE TABLE app_day (
  day         INTEGER NOT NULL,
  app_id      INTEGER NOT NULL REFERENCES app(id),
  cov         INTEGER NOT NULL CHECK (cov > 0),
  cpu_ms      INTEGER NOT NULL,
  io_kib      INTEGER NOT NULL,
  net_cov     INTEGER NOT NULL DEFAULT 0,
  rx_kib      INTEGER,
  tx_kib      INTEGER,
  metered_kib INTEGER,
  PRIMARY KEY (day, app_id)
) STRICT, WITHOUT ROWID;

-- The headlines of the past. The sentence itself is not here, only its numbers.
--   rule, variant: numbers that are never used for anything else. Rule 0: no rule found anything.
--   score: in tenths.
--   user: what the user did with it. 0: nothing, 1: followed the suggestion, 2: "It still feels slow".
CREATE TABLE verdict (
  id      INTEGER PRIMARY KEY,
  t_start INTEGER NOT NULL,
  t_end   INTEGER,
  rule    INTEGER NOT NULL,
  variant INTEGER NOT NULL,
  app_id  INTEGER REFERENCES app(id),
  score   INTEGER NOT NULL,
  args    TEXT    NOT NULL CHECK (json_valid(args)),
  user    INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE INDEX verdict_t ON verdict(t_start);
