Feature: Reading the lines of a file, each in the encoding it is in

  Scenario: A line in another encoding than the file's is read in its own
    Given the text "name,city\nAndré,Orléans\n" in "utf-8"
    And the text "José,Málaga\n" in "cp1252"
    When its lines are read
    Then the lines are [[1, "name,city\n"], [2, "André,Orléans\n"], [3, "José,Málaga\n"]]
    And line 3 has the fixes [["encoding", "read as cp1252, not as utf-8"]]
    And line 3 is shown as "Jos\\xe9,M\\xe1laga\n"
    And line 2 has the fixes []

  Scenario: A UTF-8 line in a file that isn't is read as UTF-8
    Given the text "a\nJosé\n" in "cp1252"
    And the text "Zoë\n" in "utf-8"
    When its lines are read with {"name": "cp1252", "other": "cp1252"}
    Then the lines are [[1, "a\n"], [2, "José\n"], [3, "Zoë\n"]]
    And line 3 has the fixes [["encoding", "read as utf-8, not as cp1252"]]
    And line 2 has the fixes []

  Scenario: Words in UTF-8 in a line of a single byte encoding
    Given the text "José," in "cp1252"
    And the text "Łódź\n" in "utf-8"
    When its lines are read with {"name": "cp1252", "other": "cp1252"}
    Then the lines are [[1, "José,Łódź\n"]]
    And line 1 has the fixes [["encoding", "some words read as utf-8, not as cp1252"]]

  Scenario Outline: A file in Unicode is read without issues
    Given the text "id,name\n1,Zoë\n2,Łukasz\n" in "<encoding>"
    When its lines are read
    Then the lines are [[1, "id,name\n"], [2, "1,Zoë\n"], [3, "2,Łukasz\n"]]
    And no line has a fix

    Examples:
      | encoding  |
      | utf-8     |
      | utf-8-sig |
      | utf-16    |
      | utf-16-le |
      | utf-16-be |
      | utf-32    |

  Scenario: A file in Cyrillic
    Given the text "имя,город\n" in "cp1251"
    And the text "Иванов,Москва\nПетров,Москва\nСидоров,Москва\n" in "cp1251", 40 times
    And the text "Орлов\n" in "cp1251"
    When its lines are read
    Then the encoding is "cp1251"
    And line 1 reads "имя,город\n"
    And line 2 reads "Иванов,Москва\n"
    And line 122 reads "Орлов\n"
    And no line has a fix

  Scenario: An encoding a person chooses is used for every line
    Given the text "a,b\n1,Ж\n" in "cp1251"
    When its lines are read with {"name": "cp1251", "chosen": true}
    Then the lines are [[1, "a,b\n"], [2, "1,Ж\n"]]
    And no line has a fix

  Scenario: Bytes that are no text in the chosen encoding are replaced
    Given the bytes b"a,b\n1,x\xffy\n"
    When its lines are read with {"name": "utf-8", "chosen": true}
    Then the lines are [[1, "a,b\n"], [2, "1,x\ufffdy\n"]]
    And line 2 has the fixes [["unreadable", "1 characters that are no utf-8 replaced by \ufffd"]]
    And line 2 is shown as "1,x\\xffy\n"

  Scenario: A byte that no single byte encoding has is replaced
    Given the bytes b"a\x81b\x8d\n"
    When its lines are read with {"name": "cp1252"}
    Then the lines are [[1, "a\ufffdb\ufffd\n"]]
    And line 1 has the fixes [["unreadable", "2 characters that are no cp1252 replaced by \ufffd"]]

  Scenario: Half of a character in a wide file is replaced
    Given the bytes b"a\x00\x00\xd8\n\x00"
    When its lines are read with {"name": "utf-16-le"}
    Then the lines are [[1, "a\ufffd\n"]]
    And line 1 has the fixes [["unreadable", "1 characters that are no utf-16-le replaced by \ufffd"]]

  Scenario: Every line ending ends a line, and is kept
    Given the bytes b"a\r\nb\rc\nd"
    When its lines are read
    Then the lines are [[1, "a\r\n"], [2, "b\r"], [3, "c\n"], [4, "d"]]

  Scenario: The byte order mark of UTF-8 is taken off the first line only
    Given the text "\ufeffa\n\ufeffb\n" in "utf-8"
    When its lines are read
    Then the lines are [[1, "a\n"], [2, "\ufeffb\n"]]

  Scenario: NUL is taken out of the text, and shown in the line as it was
    Given the bytes b"a\x00b\n"
    When its lines are read
    Then the lines are [[1, "ab\n"]]
    And line 1 is shown as "a\\x00b\n"

  Scenario: An empty file has no lines
    Given the bytes b""
    When its lines are read
    Then the lines are []

  Scenario: A line as long as the limit allows
    Given lines of at most 100 characters
    And the text "a\n" in "ascii"
    And the text "x" in "ascii", 93 times
    When its lines are read
    Then the lines are [[1, "a\n"], [2, "x" * 93]]

  Scenario: A line longer than the limit is refused
    Given lines of at most 100 characters
    And the text "a\n" in "ascii"
    And the text "x" in "ascii", 103 times
    When its lines are read
    Then reading the lines is refused with "line 2 has more than 100 characters"

  Scenario: A long line comes in parts with the same number
    Given the bytes b"abcdefg\nhi\n"
    When its lines are read with {"most_chars": 3}
    Then the lines are [[1, "abc"], [1, "def"], [1, "g\n"], [2, "hi\n"]]

  Scenario: A part never ends in half a character
    Given the text "a张b北\n" in "gb18030"
    When its lines are read with {"name": "gb18030", "other": "gb18030", "most_chars": 2}
    Then the lines are [[1, "a张b"], [1, "北\n"]]
    And no line has a fix

  Scenario: Lines up to a number are passed over
    Given the bytes b"a\nb\nc\n"
    When its lines are read with {"after": 2}
    Then the lines are [[3, "c\n"]]

  Scenario: Bytes that aren't UTF-8 can be kept, to be read value by value
    Given the bytes b"Jos\xe9\n"
    When its lines are read with {"name": "utf-8", "keep_bytes": true}
    Then the lines are [[1, "Jos\udce9\n"]]
    And no line has a fix

  Scenario: Bytes are not kept in an encoding a person chose
    Given the bytes b"Jos\xe9\n"
    When its lines are read with {"name": "utf-8", "chosen": true, "keep_bytes": true}
    Then the lines are [[1, "Jos\ufffd\n"]]
    And line 1 has the fixes [["unreadable", "1 characters that are no utf-8 replaced by \ufffd"]]

  Scenario: A long run of bytes that are no text comes in parts of a bounded size
    Given the bytes b"\xff" * 100000
    When its lines are read with {"name": "utf-8", "keep_bytes": true, "most_chars": 10}
    Then no part has more than 13 characters, and together they are all of it

  Scenario: A "\r\n" cut between two parts ends one line
    Given the bytes b"abc\r\ndef\n"
    When its lines are read with {"most_chars": 4}
    Then the lines are [[1, "abc\r\n"], [2, "def\n"]]

  Scenario: A "\r\n" read after the end of a part's character ends one line
    Given the bytes b"ab\xff\r\nc\n"
    When its lines are read with {"name": "utf-8", "keep_bytes": true, "most_chars": 3}
    Then the lines are [[1, "ab\udcff\r\n"], [2, "c\n"]]

  Scenario: A "\r\n" read after a short part's last character ends one line
    Given the bytes b"\r\xff\r\na"
    When its lines are read with {"name": "utf-8", "keep_bytes": true, "most_chars": 3}
    Then the lines are [[1, "\r"], [2, "\udcff\r\n"], [3, "a"]]

  Scenario: A lone "\r" at the end of a part ends its line
    Given the bytes b"abc\rdef\n"
    When its lines are read with {"most_chars": 4}
    Then the lines are [[1, "abc\r"], [2, "d"], [2, "ef\n"]]

  Scenario Outline: A chosen <name> without a byte order mark is read as little-endian
    Given the text "a,é\n" in "<name>-le"
    When its lines are read with {"name": "<name>", "chosen": true}
    Then the lines are [[1, "a,é\n"]]
    And no line has a fix

    Examples:
      | name   |
      | utf-16 |
      | utf-32 |

  Scenario: A chosen encoding that reads ASCII otherwise is split at its own line ends
    Given the text "a,b\n1,é\n" in "cp037"
    When its lines are read with {"name": "cp037", "chosen": true}
    Then the lines are [[1, "a,b\n"], [2, "1,é\n"]]
    And no line has a fix
