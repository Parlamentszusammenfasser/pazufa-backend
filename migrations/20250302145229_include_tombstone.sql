-- Add migration script here
CREATE TABLE vg_tombstone (api_id uuid PRIMARY KEY, delete_time timestamp);
CREATE INDEX vg_delete_time_index ON vg_tombstone (delete_time);
CREATE TABLE si_tombstone (api_id uuid PRIMARY KEY, delete_time timestamp);
CREATE INDEX si_delete_time_index ON si_tombstone (delete_time);
CREATE TABLE dk_tombstone (api_id uuid PRIMARY KEY, delete_time timestamp);
CREATE INDEX dk_delete_time_index ON dk_tombstone (delete_time);
