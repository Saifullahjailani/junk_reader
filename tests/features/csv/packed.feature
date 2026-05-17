Feature: Packed CSV files, and the tables they name

  Scenario Outline: A CSV packed as <packing> is read
    Given a file "users.csv" holding "id,name\n1,alice\n2,bob\n"
    And it is packed as "<packing>"
    When it is read with {"reader": "csv"}
    Then the column "name" of "users" is ["alice", "bob"]
    And the tables are ["users"]

    Examples:
      | packing  |
      | bz2      |
      | zip+gzip |
      | tar.xz   |
      | 7z       |
      | cpio     |

  Scenario Outline: Each file of an archive names its own table
    Given a zip "leak.zip" of the files {"data/cities.csv": "id,city\n1,Riga\n", "data/users.csv": "id,name\n1,alice\n2,bob\n"}
    When it is read with {"reader": "csv", "member": "data/<name>.csv"}
    Then the tables are ["<name>"]

    Examples:
      | name   |
      | cities |
      | users  |

  Scenario: The table is named by the file, without its ending
    Given a file "2023.Users.CSV" holding "id,name\n1,alice\n2,bob\n"
    When it is read with {"reader": "csv"}
    Then the tables are ["2023.Users"]

  Scenario: The table can be named
    Given a file "a.csv" holding "id,name\n1,alice\n2,bob\n"
    When it is read with {"table": "people"}
    Then the tables are ["people"]

  Scenario: A file that is no CSV by its name is read as CSV when nothing else fits
    Given a file "users.data" holding "id;name\n1;alice\n"
    When it is read
    Then the column "name" of "users" is ["alice"]
