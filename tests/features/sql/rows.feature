Feature: Every row of every INSERT and COPY is kept, and what can't be read is told
  Statements may share a line or span many, with comments anywhere and with or without
  their ;. A value that is no literal is kept as its SQL text. A row that can't be read
  is dropped as an issue with its text; the rows around it are kept.

  Scenario Outline: Both rows are read however the statements are written
    Given a file "dump.sql" holding <dump>
    When it is read
    Then the values of "t" are [["1", "a"], ["2", "b"]]
    And nothing is lost

    Examples:
      | dump                                                                                                         |
      | "INSERT INTO t VALUES (1,'a'); INSERT INTO t VALUES (2,'b');\\n"                                             |
      | "INSERT INTO t VALUES (1,'a'); -- it's a note\\nINSERT INTO t VALUES (2,'b');\\n"                            |
      | "INSERT INTO t VALUES (1,'a')\\nINSERT INTO t VALUES (2,'b')"                                                |
      | "/* a; comment\\n;\\n */\\n/* one */ INSERT INTO t VALUES (1,'a'),\\n-- it's\\n(2,'b');\\n"                  |
      | "INSERT INTO t VALUES (1,'a'),(2,'b') ON CONFLICT DO NOTHING;\\n"                                            |
      | "INSERT INTO t VALUES (1,'a'),(2,'b') ON DUPLICATE KEY UPDATE x='y;z', b=VALUES(b);\\n"                      |
      | "INSERT INTO t VALUES (1 /* one */, 'a'::character varying(20)), (2::int, 'b'::text);\\n"                    |
      | "\\ufeffINSERT INTO t VALUES (1,'a'),(2,'b');\\n"                                                            |

  Scenario: Values that are no literals are kept as they are written
    Given a file "dump.sql" with:
      """
      INSERT INTO t VALUES (1, NOW(), concat('a)', "b,"), ARRAY['x','y'], "a ""b"" c", 'z');
      INSERT INTO t VALUES (2, '2020-01-01'::date, 'n'::text, '{a,b}'::text[], _utf8mb4'c, d', 'z');
      INSERT INTO t VALUES (3, 'O'Brien, Jr', 'it's', '5' tall', O'Hara, 'z');
      """
    When it is read
    Then the values of "t" are [["1", "NOW()", "concat('a)', \"b,\")", "ARRAY['x','y']", "a \"b\" c", "z"], ["2", "2020-01-01", "n", "{a,b}", "c, d", "z"], ["3", "O'Brien, Jr", "it's", "5' tall", "O'Hara", "z"]]
    And nothing is lost

  Scenario: Rows that can't be read are dropped, and the rows around them kept
    Given a file "dump.sql" holding "INSERT INTO t VALUES (1,'a'),(2,[b),(3,'c'),(4,'d';\nINSERT INTO t VALUES (5,'e'),(6,'never closed),(7,7);\nINSERT INTO t VALUES (8,8);\nCOPY c (a) FROM stdin;\n9\n\\.\nINSERT INTO t VALUES (9,'a'),(10,'cut"
    When it is read
    Then the column "column_1" of "t" is ["1", "3", "5", "7", "8", "9"]
    And the values of "c" are [["9"]]
    And the texts lost hold ["(2,[b)", "(4,'d'", "never closed", "cut"]

  Scenario: Every column of a CREATE TABLE, and nothing else it has
    Given a file "film.sql" with:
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
    When it is read
    Then the column names of "film (old)" are ["id", "keyword", "key", "checked", "fulltext", "a_b"]
    And the rows of "film (old)" are [{"_line": 8, "id": "1", "keyword": "2", "key": "3", "checked": "4", "fulltext": "5", "a_b": "6"}, {"_line": 9, "id": "7", "a_b": "8"}]

  Scenario Outline: Rows whose columns nothing names, as a broken CREATE TABLE names none
    Given a file "t.sql" holding "<create>COPY t FROM stdin;\n1\ta\n\\.\nINSERT INTO t VALUES (3,'c' || 'd,e');\n"
    When it is read
    Then the column "column_1" of "t" is ["1", "3"]
    And the column "column_2" of "t" is ["a", "'c' || 'd,e'"]

    Examples:
      | create                                 |
      |                                        |
      | CREATE TABLE t (a int DEFAULT (1);\\n  |

  Scenario: Backslashes are escapes when standard_conforming_strings is off
    Given a file "dump.sql" with:
      """
      SET standard_conforming_strings = off;
      INSERT INTO t VALUES ('C:\\', 'it\'s');
      """
    When it is read
    Then the values of "t" are [["C:\\", "it's"]]
    And nothing is lost

  Scenario: Backslashes are no escapes when standard_conforming_strings is on, but in E''
    Given a file "dump.sql" with:
      """
      SET standard_conforming_strings = on;
      INSERT INTO t VALUES ('C:\', E'it\'s');
      """
    When it is read
    Then the values of "t" are [["C:\\", "it's"]]
    And nothing is lost

  Scenario Outline: A backslash is an escape in MySQL only
    Given a file "t.sql" holding "<first>\nINSERT INTO t VALUES (1,'C:\\new\\');\n"
    When it is read
    Then some row has the value "C:\new\"
    And found "dialect" is "<dialect>"

    Examples:
      | first                                                              | dialect |
      | PRAGMA foreign_keys = off;                                         | sqlite  |
      | BEGIN TRANSACTION;                                                 | sqlite  |
      | CREATE TABLE t (id INTEGER PRIMARY KEY AUTOINCREMENT, path TEXT);  | sqlite  |
      | CREATE TABLE sqlite_sequence(name,seq);                            | sqlite  |
      | USE [shop]\\nGO                                                    | mssql   |
      | SET IDENTITY_INSERT [dbo].[t] ON                                   | mssql   |

  Scenario: Texts with every mark SQL has come out as they were, by INSERT and by COPY
    Given 40 dumps of random texts, each as INSERTs and as COPY
    When each is read
    Then each text comes out as it was, and nothing is lost

  Scenario: Statements that change rows are skipped, and rows that aren't rows dropped
    Given a file "t.sql" with:
      """
      INSERT INTO t VALUES (1);
      INSERT INTO t SELECT * FROM u;
      DELETE FROM t WHERE id = 2;
      INSERT INTO t VALUES 1,2;
      """
    When it is read
    Then the values of "t" are [["1"]]
    And the texts lost are ["INSERT INTO t SELECT * FROM u", "DELETE FROM t WHERE id = 2", "1,2"]

  Scenario: A row of no values is dropped as blank
    Given a file "t.sql" holding "INSERT INTO t (a) VALUES (), (1);\n"
    When it is read
    Then the values of "t" are [["1"]]
    And the issue counts of "t" are {"blank": 1}

  Scenario: Columns named twice keep both values, each an issue
    Given a file "t.sql" with:
      """
      CREATE TABLE t (a int, a text, b int);
      INSERT INTO t VALUES (1, 'x', 2);
      INSERT INTO t (b, b) VALUES (3, 4);
      """
    When it is read
    Then the rows of "t" are [{"_line": 2, "a": "1", "a_2": "x", "b": "2"}, {"_line": 3, "b": "3", "b_2": "4"}]
    And the issue counts of "t" are {"header": 2}

  Scenario: An issue is of the table whose statement has it
    Given a file "t.sql" with:
      """
      INSERT INTO a VALUES (1);
      INSERT INTO b VALUES (2, 'O'Brien');
      INSERT INTO c VALUES (3, 'never closed);
      """
    When it is read
    Then the tables are ["a", "b", "c"]
    And the issue counts of "a" are {}
    And the issue counts of "b" are {"quotes": 1}
    And the issue counts of "c" are {"broken": 1}
