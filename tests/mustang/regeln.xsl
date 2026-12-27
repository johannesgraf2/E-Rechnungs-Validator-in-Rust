<?xml version="1.0" encoding="UTF-8"?>
<!-- Kleine Regeldatei im Aufbau des ISO-Skeletons, so wie Mustang sie verwendet. -->
<xsl:stylesheet xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:xs="http://www.w3.org/2001/XMLSchema"
                xmlns:svrl="http://purl.oclc.org/dsdl/svrl" xmlns:r="urn:beispiel:rechnung" version="2.0">
  <xsl:output method="xml"/>
  <xsl:template match="*" mode="schematron-select-full-path">
    <xsl:apply-templates select="." mode="schematron-get-full-path"/>
  </xsl:template>
  <xsl:template match="*" mode="schematron-get-full-path">
    <xsl:apply-templates select="parent::*" mode="schematron-get-full-path"/>
    <xsl:text>/</xsl:text>
    <xsl:choose>
      <xsl:when test="namespace-uri()=''"><xsl:value-of select="name()"/></xsl:when>
      <xsl:otherwise>
        <xsl:text>*:</xsl:text>
        <xsl:value-of select="local-name()"/>
        <xsl:text>[namespace-uri()='</xsl:text>
        <xsl:value-of select="namespace-uri()"/>
        <xsl:text>']</xsl:text>
      </xsl:otherwise>
    </xsl:choose>
    <xsl:variable name="preceding" select="count(preceding-sibling::*[local-name()=local-name(current())
                                             and namespace-uri() = namespace-uri(current())])"/>
    <xsl:text>[</xsl:text>
    <xsl:value-of select="1+ $preceding"/>
    <xsl:text>]</xsl:text>
  </xsl:template>
  <xsl:template match="text()" priority="-1"/>
  <xsl:template match="/">
    <svrl:schematron-output title="Beispiel" schemaVersion="">
      <svrl:active-pattern><xsl:apply-templates/></svrl:active-pattern>
      <xsl:apply-templates select="/" mode="M1"/>
    </svrl:schematron-output>
  </xsl:template>

  <xsl:template match="r:CrossIndustryInvoice | r:Invoice" priority="1002" mode="M1">
    <svrl:fired-rule context="r:CrossIndustryInvoice | r:Invoice"/>
    <!-- Ohne Kennung und Einstufung: ein Fehler. -->
    <xsl:choose>
      <xsl:when test="//r:TypeCode"/>
      <xsl:otherwise>
        <svrl:failed-assert test="//r:TypeCode">
          <xsl:attribute name="location"><xsl:apply-templates select="." mode="schematron-select-full-path"/></xsl:attribute>
          <svrl:text>Die Art der Rechnung fehlt.</svrl:text>
        </svrl:failed-assert>
      </xsl:otherwise>
    </xsl:choose>
    <xsl:if test="//r:TypeCode">
      <svrl:successful-report test="//r:TypeCode">
        <xsl:attribute name="id">R-0</xsl:attribute>
        <xsl:attribute name="location"><xsl:apply-templates select="." mode="schematron-select-full-path"/></xsl:attribute>
        <svrl:text>Ohne Einstufung übergeht Mustang solche Meldungen.</svrl:text>
      </svrl:successful-report>
    </xsl:if>
    <xsl:apply-templates select="*" mode="M1"/>
  </xsl:template>
  <xsl:template match="r:Name" priority="1001" mode="M1">
    <svrl:fired-rule context="r:Name"/>
    <xsl:choose>
      <xsl:when test="normalize-space(.) != ''"/>
      <xsl:otherwise>
        <svrl:failed-assert test="normalize-space(.) != ''">
          <xsl:attribute name="id">R-1</xsl:attribute>
          <xsl:attribute name="flag">fatal</xsl:attribute>
          <xsl:attribute name="location"><xsl:apply-templates select="." mode="schematron-select-full-path"/></xsl:attribute>
          <svrl:text>[R-1] Ein Name darf nicht leer sein.</svrl:text>
        </svrl:failed-assert>
      </xsl:otherwise>
    </xsl:choose>
    <xsl:choose>
      <xsl:when test="string-length(.) &lt; 10"/>
      <xsl:otherwise>
        <svrl:failed-assert test="string-length(.) &lt; 10">
          <xsl:attribute name="id">R-2</xsl:attribute>
          <xsl:attribute name="flag">warning</xsl:attribute>
          <xsl:attribute name="location"><xsl:apply-templates select="." mode="schematron-select-full-path"/></xsl:attribute>
          <svrl:text>[R-2] Der Name
            &lt;<xsl:text/><xsl:value-of select="."/><xsl:text/>&gt; ist lang.</svrl:text>
        </svrl:failed-assert>
      </xsl:otherwise>
    </xsl:choose>
    <xsl:choose>
      <xsl:when test="matches(., '^\w')"/>
      <xsl:otherwise>
        <svrl:failed-assert test="matches(., '^\w')">
          <xsl:attribute name="id">R-3</xsl:attribute>
          <xsl:attribute name="flag">information</xsl:attribute>
          <xsl:attribute name="location"><xsl:apply-templates select="." mode="schematron-select-full-path"/></xsl:attribute>
          <svrl:text>[R-3] Der Name beginnt mit einem Sonderzeichen.</svrl:text>
        </svrl:failed-assert>
      </xsl:otherwise>
    </xsl:choose>
    <xsl:if test="contains(., '&amp;')">
      <svrl:successful-report test="contains(., '&amp;')">
        <xsl:attribute name="id">R-5</xsl:attribute>
        <xsl:attribute name="flag">warning</xsl:attribute>
        <xsl:attribute name="location"><xsl:apply-templates select="." mode="schematron-select-full-path"/></xsl:attribute>
        <svrl:text>[R-5] Der Name enthält ein &amp;.</svrl:text>
      </svrl:successful-report>
    </xsl:if>
    <xsl:apply-templates select="*" mode="M1"/>
  </xsl:template>
  <!-- Bricht ab, wenn der Wert keine Zahl ist. -->
  <xsl:template match="r:Rate" priority="1000" mode="M1">
    <svrl:fired-rule context="r:Rate"/>
    <xsl:choose>
      <xsl:when test="xs:decimal(.) &gt; 0"/>
      <xsl:otherwise>
        <svrl:failed-assert test="xs:decimal(.) &gt; 0">
          <xsl:attribute name="id">R-4</xsl:attribute>
          <xsl:attribute name="location"><xsl:apply-templates select="." mode="schematron-select-full-path"/></xsl:attribute>
          <svrl:text>[R-4] Der Kurs muss positiv sein.</svrl:text>
        </svrl:failed-assert>
      </xsl:otherwise>
    </xsl:choose>
    <xsl:apply-templates select="*" mode="M1"/>
  </xsl:template>
  <xsl:template match="text()" priority="-1" mode="M1"/>
  <xsl:template match="@*|node()" priority="-2" mode="M1">
    <xsl:apply-templates select="*" mode="M1"/>
  </xsl:template>
</xsl:stylesheet>
