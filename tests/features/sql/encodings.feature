Feature: A dump is read in the encoding it has, or says it has
  A dump says its encoding with SET NAMES, client_encoding or DEFAULT CHARSET. Values in
  another encoding than the rest, and raw bytes, are read each on its own.

  Scenario Outline: The encoding is the one the dump says
    Given a dump in "<encoding>" that says "<says>" and has the text "<text>"
    When it is read
    Then the first row of "t" has the value "<text>"

    Examples:
      | says                                                | encoding  | text           |
      | /*!40101 SET NAMES cp1250 */;                       | cp1250    | Dvořák         |
      | SET client_encoding = 'WIN1251';                    | cp1251    | Ёж             |
      | SET client_encoding = 'LATIN5';                     | iso8859-9 | Şahin          |
      | CREATE TABLE `x` (`a` int) DEFAULT CHARSET=greek;   | iso8859-7 | Νίκος          |
      | SET NAMES latin1;                                   | utf-8     | Dvořák         |
      | SET NAMES latin1;                                   | cp1251    | Привет, Иванов |
      | SET NAMES latin1;                                   | cp1252    | José           |

  Scenario: Raw bytes beside text are hex, and change nothing else
    Given a file "t.sql" with a _binary value of the bytes A0 to FF and \0
    When it is read
    Then the rows of "t" are [{"_line": 2, "column_1": "Zoë", "column_2": "0xa0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedfe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f7f8f9fafbfcfdfeff00"}]
    And there are no issues

  Scenario: One value in another encoding than the rest
    Given a file "t.sql" holding b"INSERT INTO `t` VALUES ('Zo\xc3\xab','\xc5\x81ukasz','Jos\xe9');\n"
    When it is read
    Then the rows of "t" are [{"_line": 1, "column_1": "Zoë", "column_2": "Łukasz", "column_3": "José"}]
    And the issue counts of "t" are {"encoding": 1}

  Scenario: One column in another encoding than the rest
    Given a file "forum.sql" whose names are in cp1251 and the rest in UTF-8
    When it is read
    Then the rows of "m" are [{"_line": 2, "name": "Пётр Сергеевич", "title": "Модератор", "city": "Zürich"}, {"_line": 2, "name": "Ольга", "title": "Новичок", "city": "Riga"}, {"_line": 2, "name": "Иван", "title": "Гость", "city": "Kraków"}]
    And found "encoding" is "utf-8"

  Scenario: Text that was decoded wrongly before it was dumped is mended
    Given a file "m.sql" holding "INSERT INTO m VALUES ('\xd0\u02dc\xd0\xb2\xd0\xb0\xd0\xbd','Größe');\n"
    When it is read
    Then the rows of "m" are [{"_line": 1, "column_1": "Иван", "column_2": "Größe"}]

  Scenario: A dump in UTF-16, as PowerShell writes one
    Given a "utf-16" file "shop.sql" holding "INSERT INTO t VALUES (1,'Борис');\r\nINSERT INTO t VALUES (2,'x');\r\n"
    When it is read
    Then the column "column_2" of "t" is ["Борис", "x"]

  Scenario: A dump whose first megabyte is ASCII is read as it says
    Given a file "t.sql" in cp1250 with 40000 ASCII rows before one of "Dvořák"
    When it is read
    Then the last value of "column_2" of "t" is "Dvořák"

  Scenario: An encoding given is used for every line
    Given a file "t.sql" holding b"INSERT INTO t VALUES (1,'Jos\xe9');\n"
    When it is read with {"encoding": "latin-1"}
    Then the column "column_2" of "t" is ["José"]
    And found "encoding" is "iso8859-1"

  Scenario Outline: An encoding that is none is refused
    Given a file "t.sql" holding "INSERT INTO t VALUES (1);\n"
    When it is read with {"encoding": "<encoding>"}
    Then reading is refused with "encoding"

    Examples:
      | encoding |
      | hex      |
      | klingon  |
