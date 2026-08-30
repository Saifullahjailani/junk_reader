Feature: One stream over many files

  Background:
    Given a file "a.rows" with:
      """
      {"a": 1}
      {"a": 2}
      """
    And a file "b.rows" with:
      """
      # none
      """
    And a file "c.rows" with:
      """
      {"c": 1}
      """

  Scenario: A file that is refused is told, and the others are read
    When all files are read together
    Then the files and lines given are [["a.rows", 1], ["a.rows", 2], ["c.rows", 1]]
    And the files done are ["a.rows", "c.rows"]
    And the files refused are [["b.rows", "there are no rows in it"]]

  Scenario: Without being told, a refused file ends the stream
    When all files are read together, a refused one raising
    Then the files and lines given are [["a.rows", 1], ["a.rows", 2]]
    And the files done are ["a.rows"]
    And reading is refused with "there are no rows in it"

  Scenario: A Refused thrown in where a row is given is not taken for the file's
    When all files are read together, and a Refused is thrown in at the first row
    Then the Refused comes back out
    And the files refused are []
    And the reader closed "a.rows"

  Scenario: Left early, the file being read is closed
    When all files are read together, and left after the first row
    Then the reader closed "a.rows"
