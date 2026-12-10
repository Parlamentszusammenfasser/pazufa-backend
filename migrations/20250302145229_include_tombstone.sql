-- Add migration script here
CREATE TABLE vg_tombstone (id SERIAL PRIMARY KEY, api_id uuid NOT NULL UNIQUE, delete_time timestamptz NOT NULL DEFAULT now());
CREATE INDEX vg_delete_time_index ON vg_tombstone (delete_time);
CREATE TABLE si_tombstone (id SERIAL PRIMARY KEY, api_id uuid NOT NULL UNIQUE, delete_time timestamptz NOT NULL DEFAULT now());
CREATE INDEX si_delete_time_index ON si_tombstone (delete_time);
CREATE TABLE dk_tombstone (id SERIAL PRIMARY KEY, api_id uuid NOT NULL UNIQUE, delete_time timestamptz NOT NULL DEFAULT now());
CREATE INDEX dk_delete_time_index ON dk_tombstone (delete_time);
