Feature: CSV files in any encoding, and lines in another one
  The encoding is found from pieces of the file, or chosen. Each line that isn't in it
  is read in its own, and noted.

  Scenario: A line in another encoding than the file's
    Given a file "t.csv" made of "name,city\nAndré,Orléans\n".encode() + "José,Málaga\n".encode("cp1252")
    When it is read
    Then the rows of "t" are [{"_line": 2, "name": "André", "city": "Orléans"}, {"_line": 3, "name": "José", "city": "Málaga"}]
    And the issue counts of "t" are {"encoding": 1}
    And the issues of "t" are [[3, "encoding", "read as cp1252, not as utf-8"]]
    And the "encoding" issue on line 3 had "Jos\\xe9,M\\xe1laga\n" and has ["José", "Málaga"]

  Scenario: A header in another encoding than the file's is noted with the names given
    Given a file "t.csv" made of "Jos\xe9,b\n".encode("cp1252") + "1,é\n".encode()
    When it is read
    Then the columns of "t" are ["jose", "b"]
    And the "encoding" issue on line 1 had "Jos\\xe9,b\n" and has ["jose", "b"]

  Scenario Outline: The encoding <encoding> is found from the names in the file
    Given a file "t.csv" made of ("name,city\n" + <names>).encode("<encoding>")
    When it is read
    Then found "encoding" is "<encoding>"
    And the column "name" of "t" is <name>
    And there are no issues

    Examples:
      | encoding | names                                                       | name                               |
      | cp1252   | "André,Orléans\\nJosé,Málaga\\nFrançois,Besançon\\n"          | ["André", "José", "François"]      |
      | cp1252   | "José,Málaga\\n"                                             | ["José"]                           |
      | cp1252   | "Jürgen,Köln\\nJörg,Düsseldorf\\nBärbel,München\\n"           | ["Jürgen", "Jörg", "Bärbel"]       |
      | cp1250   | "Łukasz,Łódź\\nŻaneta,Kraków\\nMichał,Gdańsk\\n"              | ["Łukasz", "Żaneta", "Michał"]     |
      | cp1251   | "Иванов,Москва\\n"                                           | ["Иванов"]                         |
      | koi8-r   | "Иванов,Москва\\nПетров,Тула\\n"                              | ["Иванов", "Петров"]               |
      | cp1253   | "Γιώργος,Αθήνα\\nΜαρία,Πάτρα\\n"                              | ["Γιώργος", "Μαρία"]               |
      | cp1255   | "משה,חיפה\\nדוד,אשדוד\\n"                                     | ["משה", "דוד"]                     |
      | cp1256   | "محمد,القاهرة\\nأحمد,بغداد\\n"                                | ["محمد", "أحمد"]                   |
      | gb18030  | "张伟,北京\\n王芳,上海\\n"                                     | ["张伟", "王芳"]                   |
      | cp932    | "田中,東京\\n鈴木,大阪\\n"                                     | ["田中", "鈴木"]                   |
      | cp949    | "김철수,서울\\n이영희,부산\\n"                                 | ["김철수", "이영희"]               |

  Scenario Outline: The encoding of a large file is found from pieces all over it, of a packed one from its start
    Given pieces of 1001 bytes, 8 of them
    And a file "t.csv" made of b"a,b,c\n" + b"1,Smith,London\n" * 20000 + "Иванов,Москва\nПетров,Тула\n".encode("cp1251") * 5000 + b"1,Smith,London\n" * 20000
    And it is packed as "<packing>"
    When it is read with {"delimiter": ","}
    Then found "encoding" is "<encoding>"
    And the value 20000 of "b" in "t" is "<city>"

    Examples:
      | packing | encoding | city   |
      | none    | cp1251   | Иванов |
      | gzip    | utf-8    | Èâàíîâ |

  Scenario Outline: A character cut at the end of a piece is no other encoding
    Given pieces of 1001 bytes, 8 of them
    And a file "t.csv" made of "name\n" + <word> * 20000
    And it is packed as "<packing>"
    When it is read
    Then found "encoding" is "utf-8"
    And there are no issues

    Examples:
      | word         | packing |
      | "Köln\\n"    | none    |
      | "Köln "      | none    |
      | "Москва\\n"  | none    |
      | "Москва "    | none    |
      | "東京都\\n"  | none    |
      | "東京都 "    | none    |
      | "😀\\n"      | none    |
      | "😀 "        | none    |
      | "Köln\\n"    | gzip    |
      | "Москва "    | gzip    |
      | "東京都 "    | gzip    |
      | "😀\\n"      | gzip    |

  Scenario: A file in Cyrillic, with a short row at its end
    Given a file "t.csv" made of ("имя,город\n" + "Иванов,Москва\nПетров,Москва\nСидоров,Москва\nКузнецов,Москва\nСмирнов,Москва\nПопов,Москва\n" * 20 + "Орлов\n").encode("cp1251")
    When it is read
    Then found "encoding" is "cp1251"
    And the columns of "t" are ["imia", "gorod"]
    And the value 0 of "imia" in "t" is "Иванов"
    And the value 0 of "gorod" in "t" is "Москва"
    And the issue counts of "t" are {"short": 1}
    And the "short" issue on line 122 had "Орлов\n" and has ["Орлов", null]

  Scenario Outline: A file in <encoding> is read without issues
    Given a file "t.csv" made of "id,name\n1,Zoë\n2,Łukasz\n".encode("<encoding>")
    When it is read
    Then the columns of "t" are ["id", "name"]
    And the rows of "t" are [{"_line": 2, "id": "1", "name": "Zoë"}, {"_line": 3, "id": "2", "name": "Łukasz"}]
    And there are no issues

    Examples:
      | encoding  |
      | utf-8-sig |
      | utf-16    |
      | utf-16-le |
      | utf-16-be |
      | utf-32    |

  Scenario: An encoding that is chosen is used for every line
    Given a file "t.csv" made of "a,b\n1,Ж\n".encode("cp1251")
    When it is read with {"encoding": "cp1251"}
    Then found "encoding" is "cp1251"
    And the rows of "t" are [{"_line": 2, "a": "1", "b": "Ж"}]
    And there are no issues

  Scenario: Bytes that are no text in the chosen encoding are replaced
    Given a file "t.csv" holding b"a,b\n1,x\xffy\n"
    When it is read with {"encoding": "utf-8"}
    Then the column "b" of "t" is ["x\ufffdy"]
    And the issue counts of "t" are {"unreadable": 1}
    And the issues of "t" are [[2, "unreadable", "1 characters that are no utf-8 replaced by \ufffd"]]

  Scenario Outline: An encoding that is no text encoding is refused
    Given a file "a.csv" holding "a,b\n1,2\n"
    When it is read with {"encoding": "<encoding>"}
    Then reading is refused with "encoding"

    Examples:
      | encoding |
      | hex      |
      | klingon  |

  Scenario: A column in another encoding than the others
    Given a file "people.csv" of people with names in cp1251 and notes in UTF-8
    When it is read
    Then the column "name" of "people" is ["Иван", "Пётр Сергеевич", "Ольга", "Иван", "Пётр Сергеевич", "Ольга", "Иван", "Пётр Сергеевич", "Ольга", "Иван", "Пётр Сергеевич", "Ольга"]
    And the value 0 of "note" in "people" is "Заметка №1"

  Scenario: A file in cp1251 with a few values in UTF-8
    Given a cp1251 file "people.csv" of users, every fifth about Ольга in UTF-8
    When it is read
    Then found "delimiter" is ";"
    And the value 0 of "name" in "people" is "Пользователь номер 1"
    And the value 4 of "about" in "people" is "Ольга"

  Scenario Outline: Half an emoji that a chosen codec makes is replaced, and noted
    Given a file "t.csv" holding <data>
    When it is read with {"encoding": "<encoding>"}
    Then the rows of "t" are [{"_line": 2, "a": "\ufffdx", "b": "1"}]
    And the issue counts of "t" are {"unreadable": 1}

    Examples:
      | encoding       | data                  |
      | utf-7          | b"a,b\\n+2AA-x,1\\n"       |
      | unicode_escape | b"a,b\\n\\\\ud800x,1\\n"  |
