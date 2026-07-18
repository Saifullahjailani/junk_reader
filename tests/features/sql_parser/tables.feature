Feature: Tables, their columns and their names

  Scenario: The columns of a CREATE TABLE, none missed and none made up
    Given the dump:
      """
      CREATE TABLE `film (old)` (
        id int COMMENT 'first, (second; third', -- the id; a number
        keyword text, key text, checked boolean, fulltext tsvector,
        `a (b)` enum('x)','y'),
        # the keys, and what's checked
        PRIMARY KEY (id), KEY idx (keyword), FULLTEXT KEY `ft` (`keyword`), CHECK (id > 0)
      );
      INSERT INTO `film (old)` VALUES (1,2,3,4,5,6);
      INSERT INTO `film (old)` (`a (b)`, id) VALUES (8,7);
      """
    When it is parsed
    Then the fields of "film (old)" are [["id", "integer", "int", false, true], ["keyword", "text", "text", true, false], ["key", "text", "text", true, false], ["checked", "boolean", "boolean", true, false], ["fulltext", "text", "tsvector", true, false], ["a (b)", "text", "enum('x)','y')", true, false]]
    And the parsed columns of "film (old)" are [["id", "keyword", "key", "checked", "fulltext", "a (b)"], ["a (b)", "id"]]
    And the parsed values of "film (old)" are [["1", "2", "3", "4", "5", "6"], ["8", "7"]]
    And there are no notes

  Scenario Outline: What is no column in a CREATE TABLE
    Given the dump holding "CREATE TABLE t (a int, <part>);"
    When it is parsed
    Then the fields of "t" are [["a", "integer", "int", true, false]]

    Examples:
      | part                                     |
      | KEY idx (a)                              |
      | INDEX (a)                                |
      | UNIQUE KEY u (a)                         |
      | UNIQUE (a)                               |
      | CONSTRAINT c FOREIGN KEY (a) REFERENCES s (b) |
      | FOREIGN KEY (a) REFERENCES s (b)         |
      | CHECK (a > 0)                            |
      | FULLTEXT KEY f (a)                       |
      | SPATIAL INDEX s (a)                      |
      | EXCLUDE USING gist (a WITH =)            |
      | LIKE other                               |
      | PERIOD FOR p (a, a)                      |

  Scenario Outline: Columns named as keywords are columns
    Given the dump holding "CREATE TABLE t (<column>);"
    When it is parsed
    Then the fields of "t" are [<field>]

    Examples:
      | column            | field                                               |
      | key varchar(50)   | ["key", "text", "varchar(50)", true, false]         |
      | index int         | ["index", "integer", "int", true, false]            |
      | key int(11)       | ["key", "integer", "int(11)", true, false]          |

  Scenario: Primary keys, inline and of the table, and how a column may be written
    Given the dump:
      """
      CREATE TABLE IF NOT EXISTS "s"."t" (
        "Id" serial PRIMARY KEY,
        [Code] [varchar](10) NOT NULL,
        `name` varchar(20) CHARACTER SET utf8 NOT NULL DEFAULT '',
        n numeric(10, 2) /* money */ DEFAULT 0,
        tags text[] NOT NULL,
        grid integer ARRAY,
        doc jsonb,
        bare,
        CONSTRAINT pk PRIMARY KEY ([Code] ASC, `name`(10))
      );
      """
    When it is parsed
    Then the fields of "s.t" are [["Id", "integer", "serial", false, true], ["Code", "text", "varchar(10)", false, true], ["name", "text", "varchar(20)", false, true], ["n", "decimal", "numeric(10, 2)", true, false], ["tags", "list", "text[]", false, false], ["grid", "list", "integer ARRAY", true, false], ["doc", "object", "jsonb", true, false], ["bare", "text", "text", true, false]]

  Scenario Outline: A CREATE TABLE of every kind
    Given the dump holding '<create> (a int);'
    When it is parsed
    Then the fields of "<table>" are [["a", "integer", "int", true, false]]

    Examples:
      | create                                      | table   |
      | CREATE TEMPORARY TABLE t                    | t       |
      | CREATE GLOBAL TEMPORARY TABLE t             | t       |
      | CREATE UNLOGGED TABLE IF NOT EXISTS s.t     | s.t     |
      | create foreign table "x y"                  | x y     |
      | CREATE TABLE [a b] . [c]                    | a b.c   |
      | CREATE TABLE `a``b`                         | a`b     |
      | CREATE TABLE "a""b"                         | a"b     |

  Scenario: Columns that can't be read to their end are none: values get numbers
    Given the dump holding "CREATE TABLE t (a int DEFAULT (1);\nINSERT INTO t VALUES (1, 2);\n"
    When it is parsed
    Then what is found is [["created", "t", 1], ["rows", "t", 2]]
    And the fields of "t" are []
    And the parsed columns of "t" are [["column_1", "column_2"]]
    And there are no notes

  Scenario: A COPY with no columns, and no CREATE TABLE: its first line tells how many
    Given the dump holding "COPY t FROM stdin;\n1\ta\n\\.\nINSERT INTO t VALUES (3,'c' || 'd,e', 'f');\n"
    When it is parsed
    Then the parsed columns of "t" are [["column_1", "column_2"], ["column_1", "column_2"]]
    And the parsed values of "t" are [["1", "a"], ["3", "'c' || 'd,e'", "f"]]

  Scenario: Made up columns are as many as the widest row of the first INSERT
    Given the dump holding "INSERT INTO t VALUES (1), (1, 2, 3), (1, 2);\nINSERT INTO t VALUES (1, 2, 3, 4);\n"
    When it is parsed
    Then the parsed columns of "t" are [["column_1", "column_2", "column_3"], ["column_1", "column_2", "column_3"]]

  Scenario: A second CREATE TABLE of one name gives the columns of the INSERTs after it
    Given the dump:
      """
      CREATE TABLE t (a int);
      INSERT INTO t VALUES (1);
      CREATE TABLE t (b int, c int);
      INSERT INTO t VALUES (2, 3);
      """
    When it is parsed
    Then the parsed columns of "t" are [["a"], ["b", "c"]]

  Scenario: A table named without its schema takes the columns of one with it
    Given the dump:
      """
      CREATE TABLE "s"."t" (a int, b text);
      INSERT INTO t VALUES (1, 'x');
      """
    When it is parsed
    Then the parsed columns of "t" are [["a", "b"]]

  Scenario: Two schemas with a table of one name
    Given the dump:
      """
      CREATE TABLE public.users (id integer, name text);
      CREATE TABLE auth.users (uid integer, password text);
      INSERT INTO public.users VALUES (1, 'ann');
      INSERT INTO "auth"."users" VALUES (2, 'secret');
      CREATE TABLE logs (at text);
      """
    When it is parsed
    Then what is found is [["created", "public.users", 1], ["created", "auth.users", 2], ["rows", "public.users", 3], ["rows", "auth.users", 4], ["created", "logs", 5]]
    And the parsed columns of "public.users" are [["id", "name"]]
    And the parsed columns of "auth.users" are [["uid", "password"]]

  Scenario: SQL Server's names have the database of the last USE, before their schema
    Given the dump:
      """
      USE [shop]
      GO
      INSERT INTO [t] VALUES (1)
      INSERT INTO [dbo].[t] VALUES (2)
      INSERT INTO [other].[dbo].[t] VALUES (3)
      INSERT INTO [shop].[x] VALUES (4)
      """
    When it is parsed
    Then the parsed values are {"shop.t": [["1"]], "shop.dbo.t": [["2"]], "other.dbo.t": [["3"]], "shop.x": [["4"]]}

  Scenario: MySQL's names have the database of the last USE, unless they name one
    Given the dump:
      """
      USE `shop`;
      INSERT INTO `t` VALUES (1);
      INSERT INTO `other`.`t` VALUES (2);
      INSERT INTO `shop` VALUES (3);
      """
    When it is parsed
    Then the parsed values are {"shop.t": [["1"]], "other.t": [["2"]], "shop": [["3"]]}

  Scenario Outline: The last part of a name, out of its quotes
    Then the last name of <name> is <last>

    Examples:
      | name                | last          |
      | "`shop`.`users`"    | "users"       |
      | "[dbo].[Users]"     | "Users"       |
      | '"a""b"'            | 'a"b'         |
      | '"unclosed'         | '"unclosed'   |
      | "a . b"             | "b"           |
      | "``"                | ""            |
      | "users"             | "users"       |

  Scenario: The names of a column list, split where no quote holds the comma
    Then the column list '`a`, "b,c", [d], e' is ["a", "b,c", "d", "e"]

  Scenario Outline: The type of a column of a SQL server
    Then the type "<remote>" is <type>

    Examples:
      | remote                      | type     |
      | varchar(255)                | text     |
      | int unsigned                | integer  |
      | INTEGER                     | integer  |
      | bigint                      | integer  |
      | int8                        | integer  |
      | smallserial                 | integer  |
      | serial4                     | integer  |
      | year(4)                     | integer  |
      | interval                    | text     |
      | bool                        | boolean  |
      | boolean                     | boolean  |
      | bit                         | boolean  |
      | bit(1)                      | boolean  |
      | bit(8)                      | text     |
      | bit varying(5)              | text     |
      | tinyint(1)                  | boolean  |
      | tinyint(4)                  | integer  |
      | decimal(10,2)               | decimal  |
      | dec                         | decimal  |
      | numeric                     | decimal  |
      | real                        | decimal  |
      | double precision            | decimal  |
      | float8                      | decimal  |
      | smallmoney                  | decimal  |
      | NUMBER(10)                  | decimal  |
      | date                        | datetime |
      | daterange                   | text     |
      | datemultirange              | text     |
      | datetime2(7)                | datetime |
      | timestamp with time zone    | datetime |
      | timeuuid                    | text     |
      | smalldatetime               | datetime |
      | varbinary(16)               | binary   |
      | longblob                    | binary   |
      | bytea                       | binary   |
      | image                       | binary   |
      | rowversion                  | binary   |
      | json                        | object   |
      | jsonb                       | object   |
      | hstore                      | object   |
      | text[]                      | list     |
      | integer ARRAY               | list     |
      | nvarchar(max)               | text     |
      | uuid                        | text     |
