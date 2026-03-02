Feature: Column names a database takes

  Scenario Outline: A name is latinized
    When the name <name> is latinized
    Then the result is <fixed>

    Examples:
      | name                       | fixed          |
      | "Имя клиента"              | "imia_klienta" |
      | "Größe"                    | "grosse"       |
      | "Prénom"                   | "prenom"       |
      | "prÃ©nom"                  | "prenom"       |
      | "姓名"                     | "xing_ming"    |
      | "userName"                 | "user_name"    |
      | "userID"                   | "user_id"      |
      | "USER_ID"                  | "user_id"      |
      | "MD5Hash"                  | "md5_hash"     |
      | "  E-Mail (work)! "        | "e_mail_work"  |
      | "address.city"             | "address_city" |
      | "@id"                      | "id"           |
      | "_line"                    | "line"         |
      | "2026"                     | "c_2026"       |
      | "\\ufb01rst\\u200b name"   | "first_name"   |
      | "x" * 100                  | "x" * 63       |
      | "--"                       | ""             |
      | "a\\x00b"                  | "ab"           |
      | "Jos\\udce9"               | "jose"         |

  Scenario: Each column has a name of its own
    When the columns ["Имя", "imia", "", "x" * 70, "x" * 80, "a\x00b", None] are added
    Then the fixed names are ["imia", "imia_2", "column_3", "x" * 63, "x" * 61 + "_2", "ab", "column_7"]
    And the originals are ["Имя", "imia", "", "x" * 70, "x" * 80, "a\\x00b", None]
    And the problems are [None, "one more column imia, now imia_2", "column 3 has no name, now column_3", None, "one more column " + "x" * 63 + ", now " + "x" * 61 + "_2", None, None]

  Scenario Outline: The names DuckDB has itself are never given
    When the columns [<name>] are added
    Then the fixed names are [<fixed>]
    And the problems are [<problem>]

    Examples:
      | name              | fixed               | problem                                                       |
      | "File Index"      | "file_index_2"      | "one more column file_index, now file_index_2"                |
      | "file_row_number" | "file_row_number_2" | "one more column file_row_number, now file_row_number_2"      |

  Scenario: A column named like one with no name gets the next number
    When the columns [None, "column_2", None] are added
    Then the fixed names are ["column_1", "column_2", "column_3"]
    And the problems are [None, None, None]

  Scenario: Headers go on after a resume as they were
    When the columns ["Name", "", "name"] are added
    And the headers go on in new ones, as JSON saved them
    And the columns ["NAME", None] are added
    Then the fixed names are ["name", "column_2", "name_2", "name_3", "column_5"]
    And the originals are ["Name", "", "name", "NAME", None]
    And the problems are ["one more column name, now name_3", None]

  Scenario Outline: A free name
    When a free name is made of <name> beside <taken>
    Then the result is <free>

    Examples:
      | name    | taken                          | free      |
      | "users" | []                             | "users"   |
      | "users" | ["users"]                      | "users_2" |
      | "users" | ["users", "users_2", "users_3"] | "users_4" |

  Scenario: A free name is cut so its number fits
    When a free name of at most 5 is made of "users" beside ["users"]
    Then the result is "use_2"

  Scenario: Many columns of the same name are named quickly
    When 10000 columns "a" are added, in less than 5 seconds
    Then every fixed name is its own, and none is longer than 63
    And the last fixed name is "a_10000"

  Scenario: Long names alike, each given many times, are named quickly
    When 676 long names alike are added 20 times each, in less than 5 seconds
    Then every fixed name is its own, and none is longer than 63
