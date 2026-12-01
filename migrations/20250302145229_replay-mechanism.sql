-- Adding a metadata table to record metadata things in.

CREATE TABLE metadata(
    id SERIAL PRIMARY KEY,
    field VARCHAR UNIQUE NOT NULL,
    value VARCHAR
);
INSERT INTO metadata(field, value)
VALUES
('backend_version', '0.3.6')
;
