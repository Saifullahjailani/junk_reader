Feature: The values of a row: what a string holds, NULL, and the rest as written

  Scenario Outline: A value is what it holds, None for NULL, else as it is written
    Given the INSERT of the row <row>
    When it is parsed
    Then the parsed values of "t" are [<values>]
    And there are no notes

    Examples:
      | row                                                          | values                                                                  |
      | (,1)                                                         | [null, "1"]                                                             |
      | (1,)                                                         | ["1"]                                                                   |
      | ()                                                           | []                                                                      |
      | (1,,2)                                                       | ["1", null, "2"]                                                        |
      | (NULL, null, Null)                                           | [null, null, null]                                                      |
      | ('', "")                                                     | ["", ""]                                                                |
      | (1::bigint, TRUE::boolean, NULL::text, -2.5e3::float)        | ["1", "TRUE", null, "-2.5e3"]                                           |
      | ('{}'::jsonb, 'a' COLLATE "C", '2020-01-01'::date)           | ["{}", "a", "2020-01-01"]                                               |
      | ('a' \|\| 'b', now() - INTERVAL '1 day', 'x' AT TIME ZONE 'UTC') | ["'a' \|\| 'b'", "now() - INTERVAL '1 day'", "'x' AT TIME ZONE 'UTC'"] |
      | ('t' + INTERVAL '1 day')                                     | ["'t' + INTERVAL '1 day'"]                                              |
      | (now(), ARRAY[1,2], (1+2), f(1,'x'))                         | ["now()", "ARRAY[1,2]", "(1+2)", "f(1,'x')"]                            |
      | (0xFF, 1.10, -5, X'aB', x'00')                               | ["0xFF", "1.10", "-5", "0xab", "0x00"]                                  |
      | (_binary 'ab', N'x', n'y', _utf8mb4'z', _binary 0x1F)        | ["ab", "x", "y", "z", "0x1F"]                                           |
      | ('it''s', "a""b")                                            | ["it's", "a\"b"]                                                        |
      | (2 'b')                                                      | ["2 'b'"]                                                               |
      | ( 1 , 'a' )                                                  | ["1", "a"]                                                              |
      | ('a;b', 'c),(d', '-- e', '/* f */')                          | ["a;b", "c),(d", "-- e", "/* f */"]                                     |

  Scenario: Values that are no literals are kept as they are written
    Given the dump:
      """
      INSERT INTO t VALUES (1, NOW(), concat('a)', "b,"), ARRAY['x','y'], "a ""b"" c", 'z');
      INSERT INTO t VALUES (2, '2020-01-01'::date, 'n'::text, '{a,b}'::text[], _utf8mb4'c, d', 'z');
      INSERT INTO t VALUES (3, 'O'Brien, Jr', 'it's', '5' tall', O'Hara, 'z');
      """
    When it is parsed
    Then the parsed values of "t" are [["1", "NOW()", "concat('a)', \"b,\")", "ARRAY['x','y']", "a \"b\" c", "z"], ["2", "2020-01-01", "n", "{a,b}", "c, d", "z"], ["3", "O'Brien, Jr", "it's", "5' tall", "O'Hara", "z"]]
    And the notes are [["quotes", 3, "a quote in a value that isn't escaped, kept", "O'Brien, Jr", []], ["quotes", 3, "a quote in a value that isn't escaped, kept", "it's", []], ["quotes", 3, "a quote in a value that isn't escaped, kept", "5' tall", []]]

  Scenario: MySQL's backslash escapes, and doubled quotes, in one pass
    Given the dump:
      """
      INSERT INTO t VALUES ('a\0b', '\b\n\r\t\Z', '\\', '\'', '\"', '\%\_', '\q', 'x\'''y', "\"q""");
      """
    When it is parsed
    Then the parsed values of "t" are [["a\u0000b", "\b\n\r\t\u001a", "\\", "'", "\"", "\\%\\_", "q", "x''y", "\"q\""]]
    And there are no notes

  Scenario: A string goes on over lines, with its line ends
    Given the dump holding "INSERT INTO t VALUES ('a;\r\nb\nc', 'd\n);\nINSERT INTO t VALUES (9);\ne');\n"
    When it is parsed
    Then the parsed values of "t" are [["a;\r\nb\nc", "d\n);\nINSERT INTO t VALUES (9);\ne"]]
    And there are no notes

  Scenario: E'' strings escape in Postgres too, as MySQL's do
    Given the dump:
      """
      SET standard_conforming_strings = on;
      INSERT INTO t VALUES ('C:\', E'it\'s', E'\x41\101', 'a''b');
      """
    When it is parsed
    Then the parsed values of "t" are [["C:\\", "it's", "x41101", "a'b"]]

  Scenario: SQLite's unistr() and replace() make the strings they are written for
    Given the dump:
      """
      PRAGMA foreign_keys=OFF;
      INSERT INTO t VALUES(unistr('\0041\u0042\+000043\\'),replace('a\nb','\n',char(10)),unistr('it''s'));
      """
    When it is parsed
    Then the parsed values of "t" are [["ABC\\", "a\nb", "it's"]]

  Scenario: Outside SQLite, replace() is kept as it is written
    Given the dump:
      """
      INSERT INTO t VALUES(replace('a\nb','\n',char(10)));
      """
    When it is parsed
    Then the parsed values of "t" are [["replace('a\\nb','\\n',char(10))"]]
