Feature: Statements put together from lines, and where each ends

  Scenario Outline: Every row of every INSERT, however the statements are written
    Given the dump holding <dump>
    When it is parsed
    Then the parsed values are {"t": [["1", "a"], ["2", "b"]]}
    And there are no notes

    Examples:
      | dump                                                                                                         |
      | "INSERT INTO t VALUES (1,'a'); INSERT INTO t VALUES (2,'b');\\n"                                              |
      | "INSERT INTO t VALUES (1,'a'); -- it's a note\\nINSERT INTO t VALUES (2,'b');\\n"                              |
      | "INSERT INTO t VALUES (1,'a')\\nINSERT INTO t VALUES (2,'b')"                                                 |
      | "/* a; comment\\n;\\n */\\n/* one */ INSERT INTO t VALUES (1,'a'),\\n-- it's\\n(2,'b');\\n"                        |
      | "INSERT INTO t VALUES (1,'a'),(2,'b') ON CONFLICT DO NOTHING;\\n"                                             |
      | "INSERT INTO t VALUES (1,'a'),(2,'b') ON DUPLICATE KEY UPDATE x='y;z', b=VALUES(b);\\n"                       |
      | "INSERT INTO t VALUES (1 /* one */, 'a'::character varying(20)), (2::int, 'b'::text);\\n"                     |
      | "INSERT INTO t VALUES (1,'a'),(2,'b') RETURNING id;\\n"                                                       |
      | "INSERT IGNORE INTO t VALUES (1,'a');\\nREPLACE INTO t VALUES (2,'b');\\n"                                     |
      | "insert into t value (1,'a'),\\r\\n(2,'b');\\r\\n"                                                               |
      | "INSERT INTO t VALUES (1,'a');\\rINSERT INTO t VALUES (2,'b');\\r"                                             |
      | "INSERT INTO t OVERRIDING SYSTEM VALUE VALUES (1,'a'),(2,'b');\\n"                                            |
      | "INSERT INTO t VALUES (1,'a'), (2,'b')"                                                                      |
      | "INSERT INTO t VALUES\\n(1,'a'),\\n(2,'b');\\n"                                                                 |

  Scenario: Several statements on one line all have its number
    Given the dump holding "SET x = 1;\nCREATE TABLE t (a int); INSERT INTO t VALUES (1); INSERT INTO t VALUES (2);\n"
    When it is parsed
    Then what is found is [["created", "t", 2], ["rows", "t", 2], ["rows", "t", 2]]

  Scenario: A row's comments are passed over
    Given the dump:
      """
      INSERT INTO t VALUES (1,'a', -- c
       'b' /* d */), # e
      (2, 'c', 'd');
      """
    When it is parsed
    Then the parsed values of "t" are [["1", "a", "b"], ["2", "c", "d"]]

  Scenario Outline: The last statement may have no ";"
    Given the dump holding <dump>
    When it is parsed
    Then what is found is <found>
    And the kinds of the notes are <kinds>

    Examples:
      | dump                               | found                    | kinds       |
      | "INSERT INTO t VALUES (1)"         | [["rows", "t", 1]]       | []          |
      | "UPDATE t SET a = 1\\n"             | []                       | ["skipped"] |
      | "CREATE TABLE t (a int)"           | [["created", "t", 1]]    | []          |
      | "INSERT INTO t VALUES\\n"           | []                       | []          |
      | "INSERT INTO t VALUES (1),"        | [["rows", "t", 1]]       | []          |

  Scenario: A comment that never closes loses the text up to the next statement only
    Given the dump holding "/* it never closes\nINSERT INTO t VALUES (1);\n"
    When it is parsed
    Then what is found is [["rows", "t", 2]]
    And there are no notes

  Scenario: Lines of psql's are no statements
    Given the dump:
      """
      \connect shop
      \restrict abc
      INSERT INTO t VALUES (1);
      """
    When it is parsed
    Then the parsed values of "t" are [["1"]]
    And there are no notes

  Scenario Outline: A statement that changes rows is never run: an issue
    Given the dump holding <dump>
    When it is parsed
    Then the notes are [["skipped", 1, "never run, so what it changes is not in the rows", <before>, null]]
    And what is found is []

    Examples:
      | dump                                                  | before                                    |
      | "UPDATE t SET a = 1;\\n"                               | "UPDATE t SET a = 1"                      |
      | "DELETE FROM t WHERE a = 'x;y';\\n"                    | "DELETE FROM t WHERE a = 'x;y'"           |
      | "INSERT INTO t SELECT * FROM s;\\n"                    | "INSERT INTO t SELECT * FROM s"           |
      | "INSERT INTO t (a, b VALUES (1);\\n"                   | "INSERT INTO t (a, b VALUES (1)"          |
      | "LOAD DATA INFILE 'x.csv' INTO TABLE t;\\n"            | "LOAD DATA INFILE 'x.csv' INTO TABLE t"   |
      | "COPY t TO stdout;\\n"                                 | "COPY t TO stdout"                        |
      | "COPY t FROM '/tmp/t.csv';\\n"                         | "COPY t FROM '/tmp/t.csv'"                |
      | "MERGE INTO t USING s ON t.a = s.a;\\n"                | "MERGE INTO t USING s ON t.a = s.a"       |
      | "WITH x AS (SELECT 1) DELETE FROM t;\\n"               | "WITH x AS (SELECT 1) DELETE FROM t"      |
      | "BULK INSERT t FROM 'x';\\n"                           | "BULK INSERT t FROM 'x'"                  |

  Scenario: Statements that hold no rows are passed over without an issue
    Given the dump:
      """
      DROP TABLE IF EXISTS t;
      LOCK TABLES t WRITE;
      UNLOCK TABLES;
      ALTER TABLE t ADD COLUMN b int;
      TRUNCATE t;
      SELECT 1;
      CREATE INDEX i ON t (a);
      CREATE VIEW v AS SELECT * FROM t;
      BEGIN;
      COMMIT;
      SET search_path = public;
      DELETE FROM sqlite_sequence;
      /*!40000 ALTER TABLE `t` DISABLE KEYS */;
      """
    When it is parsed
    Then what is found is []
    And there are no notes

  Scenario: An INSERT in a function's body of several lines, after a ";", is read as rows
    # $$ is no quote to the parser, as in ATLAS
    Given the dump:
      """
      CREATE FUNCTION f() RETURNS void AS $$
      BEGIN
      PERFORM 1;
      INSERT INTO t VALUES (1);
      END;
      $$ LANGUAGE plpgsql;
      """
    When it is parsed
    Then the parsed values of "t" are [["1"]]

  Scenario: A COPY's lines go to the end mark, each a row of its own
    Given the dump holding "COPY t (a, b) FROM stdin;\n1\tx\r\n2\t\\N\n\\.\nINSERT INTO t VALUES (3, 'y');\n"
    When it is parsed
    Then what is found is [["rows", "t", 2], ["rows", "t", 3], ["rows", "t", 5]]
    And the parsed values of "t" are [["1", "x"], ["2", null], ["3", "y"]]
    And the dialect is "postgres"

  Scenario: A COPY with no end mark ends with the dump, without an issue
    Given the dump holding "COPY t (a) FROM stdin;\n1\n2\n"
    When it is parsed
    Then the parsed values of "t" are [["1"], ["2"]]
    And there are no notes

  Scenario: SQL Server's statements end where the next one starts
    Given the dump:
      """
      SET NOCOUNT ON
      INSERT INTO [t] ([a]) VALUES (1)
      UPDATE [t] SET [a] = 2
      INSERT INTO [t] ([a]) VALUES (3)
      GO
      """
    When it is parsed
    Then the parsed values of "t" are [["1"], ["3"]]
    And the notes are [["skipped", 3, "never run, so what it changes is not in the rows", "UPDATE [t] SET [a] = 2\n", null]]
    And the dialect is "mssql"

  Scenario: A GO line ends a statement and tells it is SQL Server's
    Given the dump:
      """
      CREATE TABLE t (a int)
      GO
      INSERT INTO t VALUES ('C:\x\')
      GO 2
      """
    When it is parsed
    Then the parsed values of "t" are [["C:\\x\\"]]
    And the dialect is "mssql"

  Scenario: SQL Server's routines are passed over up to GO, their INSERTs too
    Given the dump:
      """
      SET ANSI_NULLS ON
      GO
      CREATE OR ALTER PROCEDURE p AS
      BEGIN
        INSERT INTO t VALUES (1);
        UPDATE t SET a = 2;
      END
      GO
      CREATE TRIGGER tr ON t AFTER INSERT AS
        DELETE FROM t;
      GO
      INSERT INTO t VALUES (3)
      """
    When it is parsed
    Then the parsed values of "t" are [["3"]]
    And there are no notes

  Scenario Outline: A line that ends with \r alone is a line
    Given the dump holding <dump>
    When it is parsed
    Then what is found is <found>
    And the parsed values of "t" are <values>

    Examples:
      | dump                                                                   | found                              | values               |
      | "/* a\\r b */ INSERT INTO t VALUES (1,\\r 2);\\r"                      | [["rows", "t", 2]]                 | [["1", "2"]]         |
      | "INSERT INTO t VALUES (1, -- one\\r2);\\rINSERT INTO t VALUES (3);\\r" | [["rows", "t", 1], ["rows", "t", 3]] | [["1", "2"], ["3"]] |

  Scenario: Routines between DELIMITER lines are passed over, and an INSERT there ends at the mark
    Given the dump:
      """
      -- MySQL dump
      DELIMITER ;;
      CREATE TRIGGER tr BEFORE INSERT ON t FOR EACH ROW BEGIN
        SET @x = 1;
        INSERT INTO log VALUES (NEW.a);
        UPDATE t SET b = 'y';
      END ;;
      DELIMITER $$
      INSERT INTO t VALUES (1,'a;$$b'), (2,'c')$$
      DELIMITER ;
      INSERT INTO t VALUES (3,'d');
      """
    When it is parsed
    Then the parsed values are {"t": [["1", "a;$$b"], ["2", "c"], ["3", "d"]]}
    And there are no notes
