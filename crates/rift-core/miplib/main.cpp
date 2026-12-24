#include "model.h"
#include "mpsinput.h"

#include <cmath>
#include <cstring>
#include <iomanip>
#include <iostream>
#include <limits>
#include <stdexcept>

namespace
{
void string(const std::string& value)
{
    const char* hex = "0123456789abcdef";
    std::cout << '"';
    for (unsigned char ch : value)
    {
        if (ch == '"' || ch == '\\')
            std::cout << '\\' << ch;
        else if (ch < 32)
            std::cout << "\\u00" << hex[ch >> 4] << hex[ch & 15];
        else
            std::cout << ch;
    }
    std::cout << '"';
}

void number(const Rational& value)
{
    double converted = value.toNearestDouble();
    if (!std::isfinite(converted))
        throw std::range_error("numeric value is outside the binary64 range");
    std::cout << converted;
}

void bound(const Rational& value, bool finite)
{
    if (finite)
        number(value);
    else
        std::cout << "null";
}

template <class Range, class WriteItem>
void array(const Range& values, WriteItem write)
{
    std::cout << '[';
    bool comma = false;
    for (const auto& value : values)
    {
        if (comma)
            std::cout << ',';
        write(value);
        comma = true;
    }
    std::cout << ']';
}

const char* sense(const Model& model)
{
    return model.objSense == Model::MAXIMIZE ? "maximize" : "minimize";
}

template <class WriteEntry>
void entries(const Model& model, WriteEntry write)
{
    for (const Constraint* constraint : model.orderedConss)
    {
        const auto& row = static_cast<const LinearConstraint&>(*constraint);
        for (size_t i = 0; i < row.coefs.size(); ++i)
            if (!row.coefs[i].isZero())
                write(row.vars[i]->index, row.coefs[i]);
    }
}

void metadata(const Model& model)
{
    size_t nonzeros = 0;
    entries(model, [&](unsigned int, const Rational&) { ++nonzeros; });
    std::cout << "{\"name\":";
    string(model.modelName);
    std::cout << ",\"objective_sense\":\"" << sense(model) << "\",\"objective_offset\":";
    number(model.objOffset);
    std::cout << ",\"num_rows\":" << model.numConss()
              << ",\"num_columns\":" << model.numVars()
              << ",\"num_nonzeros\":" << nonzeros << ",\"column_order\":";
    array(model.orderedVars, [&](const Var* var) { string(model.originalName(var->name)); });
    std::cout << ",\"sol_aliases\":[";
    bool comma = false;
    for (const Var* var : model.orderedVars)
    {
        std::string token = model.solutionName(var->name);
        if (token != var->name)
        {
            if (comma)
                std::cout << ',';
            std::cout << '[' << var->index << ',';
            string(token);
            std::cout << ']';
            comma = true;
        }
    }
    std::cout << "]}\n";
}

// The versioned binding projection never passes through binary64. A column
// ordinal refers to the order in this stream, not to the spelling of a SOL alias.
void exactModel(const Model& model, bool sparse)
{
    size_t count = model.numConss();
    if (!sparse)
        for (const Constraint* constraint : model.orderedConss)
        {
            const auto& row = static_cast<const LinearConstraint&>(*constraint);
            if (row.hasLower() && row.hasUpper() && row.lhs != row.rhs)
                ++count;
        }
    std::cout << (sparse ? "[\"rift-sparse\",1,\"" : "[\"rift-linear\",1,\"")
              << (model.objSense == Model::MINIMIZE ? "min" : "max") << "\",";
    string(model.objOffset.toString());
    std::cout << ',' << model.numVars() << ',' << count << "]\n";
    for (const Var* v : model.orderedVars)
    {
        std::cout << "[\"c\",";
        string(model.originalName(v->name));
        std::cout << ",\"" << (v->type == Var::CONTINUOUS ? "real" : "int") << "\",";
        if (v->hasLower)
            string(v->lb.toString());
        else
            std::cout << "null";
        std::cout << ',';
        if (v->hasUpper)
            string(v->ub.toString());
        else
            std::cout << "null";
        std::cout << "]\n";
    }
    std::cout << "[\"o\",[";
    bool comma = false;
    auto emitCost = [&](unsigned int index, const Rational& coefficient) {
        if (comma)
            std::cout << ',';
        std::cout << '[' << index << ',';
        string(coefficient.toString());
        std::cout << ']';
        comma = true;
    };
    if (sparse)
    {
        for (const auto& entry : model.objectiveEntries)
            emitCost(entry.first, entry.second);
    }
    else
    {
        for (const Var* v : model.orderedVars)
            if (!v->objCoef.isZero())
                emitCost(v->index, v->objCoef);
    }
    std::cout << "]]\n";
    for (const Constraint* constraint : model.orderedConss)
    {
        const auto& row = static_cast<const LinearConstraint&>(*constraint);
        auto terms = [&]() {
            std::cout << ",[";
            bool comma = false;
            for (size_t i = 0; i < row.coefs.size(); ++i)
                if (!row.coefs[i].isZero())
                {
                    if (comma)
                        std::cout << ',';
                    std::cout << '[' << row.vars[i]->index << ',';
                    string(row.coefs[i].toString());
                    std::cout << ']';
                    comma = true;
                }
            std::cout << "]]\n";
        };
        if (sparse)
        {
            // A ranged constraint retains both bounds on the same row.
            std::cout << "[\"r\",";
            string(model.originalName(row.name));
            std::cout << ',';
            if (row.hasLower())
                string(row.lhs.toString());
            else
                std::cout << "null";
            std::cout << ',';
            if (row.hasUpper())
                string(row.rhs.toString());
            else
                std::cout << "null";
            terms();
            continue;
        }
        auto emit = [&](const char* suffix, char op, const Rational& rhs) {
            std::cout << "[\"r\",";
            string(model.originalName(row.name) + suffix);
            std::cout << ",\"" << op << "\",";
            string(rhs.toString());
            terms();
        };
        if (row.hasLower() && row.hasUpper() && row.lhs == row.rhs)
            emit("", 'E', row.lhs);
        else
        {
            if (!row.hasLower() && !row.hasUpper())
                throw std::invalid_argument("unbounded row cannot be bound");
            if (row.hasLower())
                emit(row.hasUpper() ? ":lower" : "", 'G', row.lhs);
            if (row.hasUpper())
                emit(row.hasLower() ? ":upper" : "", 'L', row.rhs);
        }
    }
}

void solverModel(const Model& model)
{
    std::cout << "{\"sense\":\"" << sense(model) << "\",\"objective_offset\":";
    number(model.objOffset);
    std::cout << ",\"columns\":";
    array(model.orderedVars, [&](const Var* var) {
        std::cout << "{\"name\":";
        string(model.originalName(var->name));
        if (std::string token = model.solutionName(var->name); token != var->name)
        {
            std::cout << ",\"sol_name\":";
            string(token);
        }
        std::cout << ",\"lower\":";
        bound(var->lb, var->hasLower);
        std::cout << ",\"upper\":";
        bound(var->ub, var->hasUpper);
        std::cout << ",\"kind\":\"" << (var->type == Var::CONTINUOUS ? "continuous" : "integer") << "\"}";
    });
    std::cout << ",\"objective\":";
    array(model.orderedVars, [](const Var* var) { number(var->objCoef); });
    std::cout << ",\"rows\":";
    array(model.orderedConss, [&](const Constraint* constraint) {
        const auto& row = static_cast<const LinearConstraint&>(*constraint);
        std::cout << "{\"name\":";
        string(model.originalName(row.name));
        std::cout << ",\"lower\":";
        bound(row.lhs, row.hasLower());
        std::cout << ",\"upper\":";
        bound(row.rhs, row.hasUpper());
        std::cout << '}';
    });

    size_t offset = 0;
    std::cout << ",\"matrix\":{\"offsets\":[0";
    for (const Constraint* constraint : model.orderedConss)
    {
        const auto& row = static_cast<const LinearConstraint&>(*constraint);
        for (const Rational& coefficient : row.coefs)
            if (!coefficient.isZero())
                ++offset;
        std::cout << ',' << offset;
    }
    std::cout << "],\"indices\":[";
    const char* delimiter = "";
    entries(model, [&](unsigned int index, const Rational&) {
        std::cout << delimiter << index;
        delimiter = ",";
    });
    std::cout << "],\"values\":[";
    delimiter = "";
    entries(model, [&](unsigned int, const Rational& coefficient) {
        std::cout << delimiter;
        number(coefficient);
        delimiter = ",";
    });
    std::cout << "]}}\n";
}

int check(Model& model, const char* path, const Rational& linear, const Rational& integer)
{
    if (!model.readSol(path))
        return 2;
    Rational objective;
    bool integral, feasible, correctObjective;
    model.check(integer, linear, integral, feasible, correctObjective, objective);
    if (!(integral && feasible && correctObjective))
        return 1;

    Rational integerViolation, boundViolation, rowViolation;
    model.maxViolations(integerViolation, boundViolation, rowViolation);
    std::cout << "{\"objective\":";
    number(objective);
    std::cout << ",\"max_bound_violation\":";
    number(boundViolation);
    std::cout << ",\"max_row_violation\":";
    number(rowViolation);
    std::cout << ",\"max_integrality_violation\":";
    number(integerViolation);
    std::cout << "}\n";
    return 0;
}
}

int main(int argc, char** argv)
{
    std::ios::sync_with_stdio(false);
    std::cout << std::setprecision(std::numeric_limits<double>::max_digits10);
    if (argc == 2 && !std::strcmp(argv[1], "--version"))
    {
        std::cout << "MIPLIB 2017 Solution Checker (MIPcc26, 2025-12-09)\n";
        return 0;
    }

    const bool inspect = argc == 3 && !std::strcmp(argv[1], "--metadata");
    const bool sparse = argc == 3 && !std::strcmp(argv[1], "--sparse");
    const bool exact = argc == 3 && !std::strcmp(argv[1], "--exact");
    const bool exportModel = argc == 3 && !std::strcmp(argv[1], "--model");
    if (!(argc == 3 || argc == 5))
    {
        std::cerr << "Usage: rift-solchecker model.mps[.gz] solution.sol [linear_tolerance integrality_tolerance]\n";
        return 3;
    }

    try
    {
        Model model;
        MpsInput parser;
        if (!parser.readMps(argv[inspect || exportModel || exact || sparse ? 2 : 1], &model, sparse))
            return 3;
        if (inspect)
            metadata(model);
        else if (exact || sparse)
            exactModel(model, sparse);
        else if (exportModel)
            solverModel(model);
        else
        {
            Rational linear(1, 1000000);
            Rational integer(1, 100000);
            if (argc == 5)
            {
                linear.fromString(argv[3]);
                integer.fromString(argv[4]);
                if (linear.isNegative() || integer.isNegative())
                    throw std::invalid_argument("solution checker tolerances must be nonnegative");
            }
            return check(model, argv[2], linear, integer);
        }
        return 0;
    }
    catch (const std::exception& error)
    {
        std::cerr << "MIPLIB Solution Checker: " << error.what() << '\n';
        return 3;
    }
}
