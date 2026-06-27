Feature: The encoding of an XML file is found, or what it declares
  lxml is given UTF-8 whatever the file says: the lines are decoded before, each on its
  own, so a value in another encoding is read right too.

  Scenario Outline: A file in the encoding it declares: <encoding>
    Given a file "a.xml" of Ж and Ё, declared and written in "<encoding>"
    When it is read
    Then the column "value" of "u" is ["Ж", "Ё"]
    And found "encoding" is "<found>"
    And there are no issues

    Examples:
      | encoding     | found  |
      | windows-1251 | cp1251 |
      | utf-16       | utf-16 |
      | utf-8        | utf-8  |

  Scenario Outline: A file in <encoding> that declares nothing
    Given a file "a.xml" written in "<encoding>": "<r><u>Zoë</u><u>Ёж</u></r>"
    When it is read
    Then the column "value" of "u" is ["Zoë", "Ёж"]

    Examples:
      | encoding  |
      | utf-16    |
      | utf-16-le |
      | utf-32    |
      | utf-8-sig |

  Scenario: A value in another encoding than the file's
    Given a UTF-8 file "users.xml" of users, the second named in cp1251
    When it is read
    Then the column "name" of "user" is ["Пётр Сергеевич", "Ольга", "Иван"]
    And found "encoding" is "utf-8"
    And the issues of "user" are [[2, "encoding", "read as cp1251, not as utf-8"]]

  Scenario: The encoding chosen is used for every line, whatever the file declares
    Given a file "a.xml" written in "cp1251": '<?xml version="1.0" encoding="utf-8"?>\n<r><u>Ж</u><u>Ё</u></r>'
    When it is read with {"encoding": "cp1251"}
    Then the column "value" of "u" is ["Ж", "Ё"]
    And found "encoding" is "cp1251"

  Scenario: An encoding Python doesn't know is refused
    Given a file "a.xml" holding "<r><u>1</u><u>2</u></r>"
    When it is read with {"encoding": "klingon"}
    Then reading is refused with "unknown encoding: klingon"
