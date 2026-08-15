Feature: Only the tables asked for are read
  A name is a table's whole name, or its last parts: "users" is public.users and
  auth.users, "auth.users" is only auth.users. What was asked for and isn't there, and
  what is there and wasn't asked for, are found.

  Background:
    Given a file "app.sql" with:
      """
      CREATE TABLE public.users (id integer, name text);
      CREATE TABLE auth.users (uid integer, password text);
      INSERT INTO public.users VALUES (1, 'ann');
      INSERT INTO "auth"."users" VALUES (2, 'secret');
      CREATE TABLE logs (at text);
      """

  Scenario: Every table of a name, in any schema
    When it is read with {"only_tables": ["users", "people"]}
    Then the tables are ["public.users", "auth.users"]
    And the rows of "public.users" are [{"_line": 3, "id": "1", "name": "ann"}]
    And the rows of "auth.users" are [{"_line": 4, "uid": "2", "password": "secret"}]
    And found "missing" is ["people"]
    And found "left_out" is ["logs"]

  Scenario: The table of one schema
    When it is read with {"only_tables": ["auth.users"]}
    Then the tables are ["auth.users"]
    And found "left_out" is ["public.users", "logs"]

  Scenario: No name asked for is there
    When it is read with {"only_tables": ["people"]}
    Then reading is refused with "the dump has no table people. It has: public.users, auth.users, logs"

  Scenario: An empty list is all of them
    When it is read with {"only_tables": []}
    Then the tables are ["public.users", "auth.users", "logs"]
    And found "dialect" is "unknown"

  Scenario: More than 1,000 names are too many
    When 1001 names are given as only_tables
    Then the reader says "only_tables must have at most 1,000 names"

  Scenario Outline: Names that are no list of texts are refused before reading
    When only_tables is <given>
    Then the reader says "only_tables must be a list of table names"

    Examples:
      | given             |
      | "users"           |
      | ["users", None]   |
      | [1]               |
      | [""]              |
      | iter(["users"])   |
      | {"users": 1}      |

  Scenario: The names asked for are shown at most 20 of them
    When it is read with {"only_tables": ["a1", "a2", "a3", "a4", "a5", "a6", "a7", "a8", "a9", "a10", "a11", "a12", "a13", "a14", "a15", "a16", "a17", "a18", "a19", "a20", "a21"]}
    Then reading is refused with "the dump has no table a1 or a2 or a3 or a4 or a5 or a6 or a7 or a8 or a9 or a10 or a11 or a12 or a13 or a14 or a15 or a16 or a17 or a18 or a19 or a20 or more. It has:"

  Scenario Outline: A statement that changes rows is an issue of the table it names
    Given a file "a.sql" with:
      """
      CREATE TABLE users (id int);
      INSERT INTO users VALUES (1);
      CREATE TABLE orders (id int);
      INSERT INTO orders VALUES (1);
      <statement>;
      """
    When it is read with {"only_tables": <only>}
    Then the issue counts of "users" are <users>
    And the issue counts of "orders" are {}

    Examples:
      | statement                               | only                  | users            |
      | UPDATE users SET id = 2                 | ["users", "orders"]   | {"skipped": 1}   |
      | DELETE FROM `users` WHERE id = 1        | ["users", "orders"]   | {"skipped": 1}   |
      | UPDATE logs SET id = 2                  | ["users", "orders"]   | {}               |

  Scenario: Names of megabytes are cut short in the reason
    Given a file "a.sql.gz" gzipped from "".join(f"INSERT INTO t{i}{'a' * 1000000} VALUES (1);\n" for i in range(3))
    When it is read with {"only_tables": ["zz"]}
    Then reading is refused with "the dump has no table zz. It has: t0aaa"
    And the reason has at most 700 characters
